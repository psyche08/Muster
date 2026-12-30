//! What the shell reports back: effect results and lifecycle events.

use super::*;
use muster_i18n::t;

/// A local prompt can only resume its original foreground lease. Its
/// answer never carries signature bytes for a different operation.
fn current_local_lease(state: &State, pending: &PendingPresence) -> bool {
    let Req::LockedUseExecute(request) = &pending.request else {
        return false;
    };
    let Some((device, nonce)) = &state.locked else {
        return false;
    };
    !state.embedded
        && state.foreground
        && device == &pending.device
        && request.signature.is_empty()
        && state
            .locked_use_auth
            .as_ref()
            .is_some_and(|p| p.local_prompt)
        && muster_core::locked_use::Challenge::decode(&request.challenge)
            .is_ok_and(|challenge| nonce == challenge.nonce())
}

pub fn effect_result(state: &mut State, ctx: &Ctx, id: u64, result: app::EffectResult) {
    let Some(kind) = state.effects.remove(&id) else {
        return;
    };
    match kind {
        EffectKind::ScanQr => {
            if !result.ok {
                if !result.error.is_empty() {
                    state.toast(result.error, true);
                }
                return;
            }
            let text = result.text.trim().to_string();
            if !text.starts_with("muster1:") {
                state.toast(t!(shell::NOT_AN_INVITE), true);
                return;
            }
            let (name, kind) = state
                .self_info
                .as_ref()
                .map(|i| (i.name.clone(), i.kind.clone()))
                .unwrap_or_default();
            intent(
                state,
                ctx,
                app::Intent {
                    it: Some(It::JoinNetwork(app::JoinNetwork {
                        invite_text: text,
                        device_name: name,
                        device_kind: kind,
                    })),
                },
            );
        }
        EffectKind::Uncover => {
            if !result.ok {
                state.toast(
                    if result.error.is_empty() {
                        t!(shell::AUTHENTICATION_CANCELLED)
                    } else {
                        result.error
                    },
                    true,
                );
                return;
            }
            let device = state.self_id.clone();
            admin_request(
                state,
                ctx,
                "cover",
                device,
                Req::DeviceSetCover(v1::DeviceSetCoverRequest { on: false }),
            );
        }
        EffectKind::Authenticate | EffectKind::LockedUseAuth => {
            let Some(pending) = state.presence.take() else {
                return;
            };
            if pending.effect_id != id {
                state.presence = Some(pending);
                return;
            }
            let what = match pending.action_id.split('-').next() {
                Some("send") => "send",
                Some("respond") => "respond",
                Some("terminal_result") => "terminal_result",
                _ => "other",
            };
            let mut diagnostic = crate::send_diagnostics::Trace::new(
                ctx.shell.clone(),
                what,
                &pending.device,
                &pending.request,
            );
            diagnostic.stage("authentication_result");
            let authenticated = result.ok
                && match kind {
                    EffectKind::LockedUseAuth => {
                        result.data.is_empty() && current_local_lease(state, &pending)
                    }
                    _ => !result.data.is_empty(),
                };
            diagnostic.event(if authenticated {
                "authenticated"
            } else {
                "authentication_cancelled"
            });
            if !authenticated {
                if matches!(pending.request, Req::DeviceSetBlackout(_)) {
                    super::device_blackout::failed(state, Some(&pending.device));
                }
                if matches!(pending.request, Req::BrowserCall(_)) {
                    state.browser.busy = false;
                    state.browser.result = t!(shell::AUTHENTICATION_CANCELLED);
                }
                // cancel_locked needs the original action and draft to
                // release a pending native creation or restore a send.
                if state.locked.is_some() && matches!(pending.request, Req::LockedUseExecute(_)) {
                    state.presence = Some(pending);
                }
                cancel_locked(state, ctx, CancelReason::Authentication);
                state.toast(
                    if result.error.is_empty() {
                        t!(shell::AUTHENTICATION_CANCELLED)
                    } else {
                        result.error
                    },
                    true,
                );
                return;
            }
            if matches!(pending.request, Req::BrowserCall(_)) {
                let backend = ctx.backend.clone();
                let self_id = state.self_id.clone();
                spawn(ctx, async move {
                    let result = async {
                        let client = backend.client_for(&pending.device, &self_id).await?;
                        let call = client
                            .start_presigned(pending.call_id, pending.request, result.data)
                            .await?;
                        browser_result(call.finish().await?)
                    }
                    .await;
                    Msg::BrowserResult {
                        device: pending.device,
                        result,
                    }
                });
                return;
            }
            if let Req::LockedUseExecute(mut request) = pending.request.clone() {
                request.signature = result.data;
                let what = match pending.action_id.split('-').next() {
                    Some("send") => "send",
                    Some("terminal_result") => "terminal_result",
                    Some("respond") => "respond",
                    Some("chat") => "chat",
                    Some("manual") => "manual",
                    Some("native_create") => "native_create",
                    _ => "interrupt",
                };
                op_request_from(
                    state,
                    ctx,
                    what,
                    pending.device,
                    Req::LockedUseExecute(request),
                    pending.response_origin,
                );
                return;
            }
            state.busy += 1;
            let self_id = state.self_id.clone();
            let backend = ctx.backend.clone();
            let what: &'static str = match pending.action_id.split('-').next() {
                Some("policy") => "policy",
                Some("remove") => "remove",
                Some("scopes") => "scopes",
                Some("decide") => "decide",
                _ => "admin",
            };
            spawn(ctx, async move {
                let result = async {
                    let client = backend.client_for(&pending.device, &self_id).await?;
                    let call = client
                        .start_presigned(pending.call_id, pending.request, result.data)
                        .await?;
                    match call.finish().await? {
                        Resp::NetworkStatus(status) => Ok(Some(status)),
                        _ => Ok(None),
                    }
                }
                .await;
                Msg::Done { what, result }
            });
        }
        EffectKind::PrepareUpdate => {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            {
                // The standalone viewer leaves musterd running. During
                // lease acquisition the user may have started editing or
                // opened a stream. Release the fence and retry when idle.
                if ctx.shell.desktop_product() == crate::desktop_update::Product::Gpui
                    && ((!result.ok && result.text == "defer") || !state.can_update_unattended())
                {
                    state.update_lease = None;
                    state.desktop_update.status = "deferred".into();
                    state.desktop_update.can_check = true;
                    state.desktop_update.can_install = state.update_prepared.is_some();
                    state.desktop_update.error = result.error;
                    return;
                }
                let prepared = state.update_prepared.clone();
                spawn(ctx, async move {
                    Msg::UpdateApplied(if result.ok {
                        tokio::task::spawn_blocking(move || {
                            prepared
                                .ok_or_else(|| t!(shell::NO_VERIFIED_UPDATE))
                                .and_then(|p| p.apply(result.text == "foreground"))
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    } else {
                        Err(result.error)
                    })
                });
            }
        }
        EffectKind::DesktopHelper => {
            if !result.ok {
                state.desktop_setup_error = result.error;
            }
        }
        EffectKind::ActivateNetwork => {
            if result.ok {
                // Only a retry hint: roster, TLS and availability remain
                // owned by the daemon's authenticated network transport.
                ctx.backend.network_changed();
            } else {
                log::warn!("OS network activation: {}", result.error);
            }
        }
        EffectKind::FileGuard(step) => super::file_guard::effect_result(state, ctx, step, result),
        EffectKind::Playback => {
            if !result.ok {
                state.toast(muster_i18n::t!(voice::PLAY_FAILED), true);
            }
        }
        EffectKind::Translation => {
            if let Some(reply) = state.translation.device_requests.remove(&id) {
                let _ = reply.send(result);
            }
        }
        EffectKind::Speech => super::voice::speech_result(state, id, result),
        EffectKind::InstallUpdate => super::app_update::install_opened(state, ctx, id, &result),
        EffectKind::Other => {}
    }
}

pub fn lifecycle(state: &mut State, ctx: &Ctx, event: app::Lifecycle) {
    crate::session_diagnostics::emit(
        ctx.shell.as_ref(),
        serde_json::json!({"record_type":"lifecycle",
        "event":event.as_str_name(), "trace_id":state.chat.as_ref().and_then(|c| c.load_trace.as_ref()).map(|t| t.id())}),
    );
    match event {
        app::Lifecycle::Foreground => {
            state.foreground = true;
            if let Some(preference) = state.locked_use_auth.as_mut() {
                preference.refresh();
            }
            // Before the reconnect: failures while suspended count again,
            // and members found unreachable meanwhile get another round.
            ctx.backend.suspend(false);
            multica::discover(state, ctx);
            reconnect(state, ctx);
            terminals::foreground_terminal(state, ctx);
            super::send_recovery::restore(state, ctx);
            // Phones stay in memory for days between launches (ADR 0021).
            super::app_update::launch(state, ctx);
        }
        app::Lifecycle::Background => {
            state.foreground = false;
            if state.embedded {
                state.desktop_session = None;
            }
            multica::background(state);
            // The main list stops; the menu bar feed (`menu_watches`, ADR
            // 0017) and the desk watch (ADR 0017) do not: a desktop's panel
            // and icon follow sessions and sharing while every window is
            // closed.
            state.catalog_watches.clear();
            state.agents_search = None;
            state.agents_search_epoch += 1;
            state.agents.searching = false;
            state.send_recoveries.clear();
            // Suspended links fail by design: no evidence about anyone.
            ctx.backend.suspend(true);
            if state.embedded {
                // The next foreground catch-up repairs the stream from history.
                // Do not continuously decode/render/cache a hidden phone chat.
                flush_chat_cache(state, ctx);
                if let Some(chat) = &mut state.chat {
                    chat.watch = None;
                }
                state.device_watch = None;
            }
            if state
                .presence
                .as_ref()
                .is_some_and(|p| matches!(p.request, Req::BrowserCall(_)))
            {
                if let Some(p) = state.presence.take() {
                    state.effects.remove(&p.effect_id);
                }
                state.browser.busy = false;
                state.browser.result = t!(shell::BROWSER_CANCELLED_IN_BACKGROUND);
            }
            let epoch = state.chat_call_epoch;
            cancel_locked(state, ctx, CancelReason::Background);
            super::translation::keep(state, epoch);
            terminals::background_terminal(state);
        }
        app::Lifecycle::NetworkChanged => {
            if state.foreground || !state.embedded {
                reconnect(state, ctx);
            } else {
                ctx.backend.network_changed();
            }
            // The feed reconnects too; its rows stay until the hosts answer.
            super::menu_bar::restart(state, ctx);
        }
        app::Lifecycle::Terminating => {
            flush_chat_cache(state, ctx);
            cancel_locked(state, ctx, CancelReason::Terminating);
            state.cancel_all();
        }
    }
}

/// After a network change or a return from the background: the link
/// re-registers and re-probes, the basics reload (the device watch
/// re-opens by itself), and the chat starts a fresh watch plus history
/// catch-up. Cancelled watch results cannot touch the new view. Terminals stay as they were: an ended one is re-opened by the
/// user, an SSH session runs on its own stream.
pub(super) fn reconnect(state: &mut State, ctx: &Ctx) {
    activate_network(state, ctx);
    ctx.backend.network_changed();
    load_basics(state, ctx);
    // A runtime that was not up at launch answers now (ADR 0010).
    super::voice::ensure_loaded(state, ctx);
    if state.workspace() == Screen::Agents {
        load_catalog(state, ctx);
    }
    if let Some((device, session)) = state.chat_target()
        && state.on_path(Screen::Chat)
    {
        watch_agent(state, ctx, device, session);
    }
}

/// After Back: streams that only a left screen shows stop. The chat's live
/// watch ends (its cache is flushed; opening it again catches up from
/// history) and an attached remote terminal detaches (the session keeps
/// running on its device). An in-app SSH session keeps its connection; only
/// its frames leave the view. Returning to a chat whose watch was stopped
/// meanwhile (a background return on a child screen) watches it again.
pub(super) fn release_hidden(state: &mut State, ctx: &Ctx) {
    if !matches!(
        state.screen,
        Screen::Terminals | Screen::Terminal | Screen::Chat
    ) {
        state.terminal_creation = None;
    }
    if !state.on_path(Screen::Chat) && state.chat.as_ref().is_some_and(|c| c.watch.is_some()) {
        flush_chat_cache(state, ctx);
        if let Some(chat) = &mut state.chat {
            chat.watch = None;
        }
    }
    if state.screen == Screen::Chat
        && state.chat.as_ref().is_some_and(|c| c.watch.is_none())
        && let Some((device, session)) = state.chat_target()
    {
        watch_agent(state, ctx, device, session);
    }
    if !state.on_path(Screen::Terminal)
        && state
            .terminal
            .as_ref()
            .is_some_and(|t| matches!(t.kind, TerminalKind::Remote { .. }))
    {
        state.terminal = None;
    }
}

pub(super) fn activate_network(state: &mut State, ctx: &Ctx) {
    if !state.embedded
        || !state.foreground
        || state
            .effects
            .values()
            .any(|k| *k == EffectKind::ActivateNetwork)
        || state
            .last_network_activation
            .is_some_and(|last| last.elapsed() < std::time::Duration::from_secs(30))
    {
        return;
    }
    state.last_network_activation = Some(std::time::Instant::now());
    let endpoint = muster_net::doh::bootstrap_endpoint();
    effect(
        state,
        ctx,
        EffectKind::ActivateNetwork,
        app::effect::Ef::ActivateNetwork(app::ActivateNetwork {
            address: endpoint.ip().to_string(),
            port: u32::from(endpoint.port()),
            timeout_ms: 3000,
        }),
    );
}

/// A desktop draws (or clears) the privacy cover its daemon records; the
/// shell never decides on its own, it only follows the state.
pub(super) fn follow_cover(state: &mut State, ctx: &Ctx, covered: bool) {
    if ctx.backend.daemon().is_some() {
        return;
    }
    if state.cover_shown == Some(covered) {
        return;
    }
    if state.cover_shown.is_none() && !covered {
        state.cover_shown = Some(false);
        return;
    }
    state.cover_shown = Some(covered);
    effect(
        state,
        ctx,
        EffectKind::Other,
        app::effect::Ef::Cover(app::Cover { on: covered }),
    );
}
