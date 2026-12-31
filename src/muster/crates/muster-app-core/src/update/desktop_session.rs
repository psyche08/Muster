use super::*;
use crate::daemon_text::Shown;
use crate::state::DesktopSession;
use muster_i18n::{k, t};
use muster_proto::v1::{
    desktop_keyboard::{Input, Stroke},
    desktop_session_progress::Phase,
    desktop_session_request::Action,
    event::Ev,
};

// The shell learns it lost the surface after navigation. Ordinary key
// input is already blocked at that point. Release just the physical keys
// the reducer previously sent down, through that same session's FIFO.
pub(crate) fn release_hidden(state: &mut State) {
    if state.screen == Screen::Remote {
        return;
    }
    let Some(s) = state
        .desktop_session
        .as_mut()
        .filter(|s| !s.held.is_empty())
    else {
        return;
    };
    let held = std::mem::take(&mut s.held);
    let Some(queue) = s.pointer.as_ref().filter(|_| s.keyboard) else {
        return;
    };
    for code in held {
        let release = Action::Keyboard(v1::DesktopKeyboard {
            session: s.id,
            input: Some(Input::Stroke(Stroke {
                code,
                down: false,
                modifiers: 0,
            })),
        });
        if queue.try_send(release).is_err() {
            state.desktop_session = None;
            state.toast(t!(desktop_session::QUEUE_FULL), true);
            return;
        }
    }
}

pub(super) fn start(state: &mut State, ctx: &Ctx, mut request: v1::DesktopSessionRequest) {
    if let Some(input @ (Action::Pointer(_) | Action::Keyboard(_))) = request.action.as_ref() {
        if let Some(session) = state
            .desktop_session
            .as_mut()
            .filter(|s| s.device == request.device)
        {
            let eligible = match input {
                Action::Pointer(p) => {
                    session.mouse
                        && session.id == p.session
                        && (state.screen == Screen::Remote
                            || p.kind == v1::desktop_pointer::Kind::DragEnd as i32)
                }
                Action::Keyboard(k) => {
                    // Keep the held set bounded to the same physical key
                    // range accepted by the desktop viewer.
                    session.keyboard
                        && session.id == k.session
                        && state.screen == Screen::Remote
                        && !matches!(&k.input, Some(Input::Stroke(key))
                            if !(1..=0xfe).contains(&key.code) || key.modifiers > 0x0f)
                }
                _ => false,
            };
            if eligible && let Some(queue) = &session.pointer {
                if queue.try_send(input.clone()).is_err() {
                    state.desktop_session = None;
                    log::warn!("Desktop viewer input queue could not accept an event");
                    state.toast(t!(desktop_session::QUEUE_FULL), true);
                } else if let Action::Keyboard(k) = input
                    && let Some(Input::Stroke(key)) = &k.input
                {
                    if key.down {
                        session.held.insert(key.code);
                    } else {
                        session.held.remove(&key.code);
                    }
                }
            }
        }
        return;
    }
    let remote = (state.screen == Screen::Remote).then(|| crate::render::remote_workspace(state));
    if !(remote
        .as_ref()
        .is_some_and(|v| !v.selected_device.is_empty() && v.selected_device == request.device)
        || state.screen == Screen::Device && request.device == state.target())
    {
        return;
    }
    if let Some(Action::ConfirmTakeover(token)) = request.action {
        if let Some(s) = state.desktop_session.as_mut()
            && s.device == request.device
            && s.takeover.as_ref().is_some_and(|p| p.confirmation == token)
        {
            s.takeover = None;
            super::network::admin_request(
                state,
                ctx,
                "desktop takeover",
                state.self_id.clone(),
                Req::DesktopSession(request),
            );
        }
        return;
    }
    if state.desktop_session.is_some() {
        return;
    }
    let actions = crate::render::device_actions(state);
    if matches!(request.action, Some(Action::RememberAccess(_))) {
        if actions.can_share_desktop {
            super::network::admin_request(
                state,
                ctx,
                "desktop permission",
                state.self_id.clone(),
                Req::DesktopSession(request),
            );
        }
        return;
    }
    let allowed = match request.action {
        Some(Action::ShareView(_) | Action::ShareMouse(_)) => actions.can_share_desktop,
        Some(Action::ViewNative(_)) => {
            cfg!(any(
                target_vendor = "apple",
                target_env = "ohos",
                target_os = "linux"
            )) && remote.as_ref().is_some_and(|v| v.can_connect)
        }
        Some(Action::ViewInWindow(hwnd)) => {
            remote
                .as_ref()
                .map_or(actions.can_view_desktop, |v| v.can_connect)
                && hwnd != 0
        }
        _ => false,
    };
    if !allowed {
        return;
    }
    let id = crate::state::next_content_revision();
    let (watch, token) = state.new_watch();
    let native = matches!(request.action, Some(Action::ViewNative(_)));
    let settings = state.desktop_preferences.settings;
    if native {
        request.action = Some(Action::ViewVideo(v1::ConfiguredDesktopViewer {
            session: id,
            settings: Some(settings),
        }));
    } else if let Some(Action::ViewInWindow(window)) = request.action
        && settings != crate::desktop_preferences::DEFAULT_SETTINGS
    {
        request.action = Some(Action::ViewConfiguredWindow(v1::ConfiguredDesktopWindow {
            window,
            settings: Some(settings),
        }));
    }
    let (pointer, mut input) = tokio::sync::mpsc::channel(32);
    let device = request.device.clone();
    state.desktop_session = Some(DesktopSession {
        pointer: native.then_some(pointer),
        held: Default::default(),
        keyboard: false,
        mouse: false,
        jpeg: Vec::new(),
        opened_from: state.screen,
        device: request.device.clone(),
        id,
        status: t!(desktop_session::OPENING),
        takeover: None,
        _watch: watch,
    });
    let client = ctx.backend.local();
    let tx = ctx.tx.clone();
    let shell = ctx.shell.clone();
    spawn(ctx, async move {
        // A delayed reducer needs only the latest frame. Keep at most one
        // pending notification for this lease, including while another tab is open.
        let latest = std::sync::Arc::new(std::sync::Mutex::new(None));
        let session = async {
            let mut call = client.start(Req::DesktopSession(request)).await?;
            while let Some(event) = call.events.recv().await {
                if let Ev::DesktopVideo(unit) = event {
                    if !native || !(4..=4 * 1024 * 1024).contains(&unit.len()) {
                        return Err(unexpected());
                    }
                    // Decode one access unit at a time. Do not occupy a
                    // runtime worker during Linux software decoding.
                    #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
                    let accepted = {
                        let decoder = shell.clone();
                        tokio::task::spawn_blocking(move || decoder.submit_desktop_video(id, &unit))
                            .await
                            .unwrap_or(false)
                    };
                    #[cfg(not(all(target_os = "linux", not(target_env = "ohos"))))]
                    let accepted = shell.submit_desktop_video(id, &unit);
                    if !accepted {
                        return Err(Error::Unavailable(t!(desktop_session::VIDEO_FAILED).into()));
                    }
                    continue;
                }
                if let Ev::DesktopFrame(frame) = event {
                    if !native || frame.len() > 768 * 1024 {
                        return Err(unexpected());
                    }
                    let notify = latest.lock().unwrap().replace(frame).is_none();
                    if notify
                        && tx
                            .send(loop_message(Msg::DesktopFrame(id, latest.clone())))
                            .is_err()
                    {
                        return Ok(());
                    }
                    continue;
                }
                let Ev::DesktopSession(event) = event else {
                    return Err(unexpected());
                };
                Phase::try_from(event.phase).map_err(|_| unexpected())?;
                if tx
                    .send(loop_message(Msg::DesktopProgress(id, event)))
                    .is_err()
                {
                    return Ok(());
                }
            }
            match call.finish().await? {
                Resp::Ack(_) => Ok(()),
                _ => Err(unexpected()),
            }
        };
        let pointer_calls = async {
            while let Some(p) = input.recv().await {
                client
                    .call(Req::DesktopSession(v1::DesktopSessionRequest {
                        device: device.clone(),
                        action: Some(p),
                    }))
                    .await?;
            }
            std::future::pending::<Result<(), Error>>().await
        };
        let result = tokio::select! {biased; _=token.cancelled()=>Ok(()), r=session=>r,r=pointer_calls,if native=>r};
        if native {
            shell.on_desktop_video(id, &[]);
        }
        Msg::DesktopFinished(id, result)
    });
}
/// Shown while a control session carries the mouse but not the keyboard.
fn keyboard_off_status() -> &'static str {
    muster_i18n::text(k::desktop_session::KEYBOARD_OFF)
}
pub(super) fn progress(state: &mut State, id: u64, event: v1::DesktopSessionProgress) {
    let Ok(phase) = Phase::try_from(event.phase) else {
        return;
    };
    if let Some(s) = state.desktop_session.as_mut().filter(|s| s.id == id) {
        s.mouse = event.mouse && phase == Phase::Visible;
        s.keyboard = event.keyboard && phase == Phase::Visible;
        if !s.keyboard {
            s.held.clear();
        }
        s.takeover = if phase == Phase::Occupied {
            event.takeover
        } else {
            None
        };
        s.status = match phase {
            Phase::Occupied => muster_i18n::text(k::desktop_session::OCCUPIED),
            Phase::Offered => muster_i18n::text(k::desktop_session::OFFERED),
            Phase::Starting => muster_i18n::text(k::desktop_session::STARTING),
            // Keys pressed in a mouse-only session go nowhere; say so rather
            // than leave the viewer guessing.
            Phase::Visible if s.mouse && !s.keyboard => keyboard_off_status(),
            Phase::Visible => muster_i18n::text(k::desktop_session::VIEWING),
        }
        .into();
    }
}
pub(super) fn finish(state: &mut State, id: u64, result: Result<(), Error>) {
    if !state.desktop_session.as_ref().is_some_and(|s| s.id == id) {
        return;
    }
    state.desktop_session = None;
    match result {
        Ok(()) => state.toast(t!(desktop_session::ENDED), false),
        Err(e) => {
            log::warn!("Desktop session failed: {e}");
            state.toast(e.shown(), true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn remote_workspace_lists_paired_desktops_without_connecting_on_selection() {
        let mut state = State::new(false, None);
        let member = |id: &str, kind: &str, local| v1::MemberView {
            device_id: id.into(),
            kind: kind.into(),
            is_self: local,
            connected: true,
            ..Default::default()
        };
        state.network = Some(v1::NetworkStatus {
            members: vec![
                member("here", "desktop", true),
                member("peer", "desktop", false),
                member("phone", "phone", false),
            ],
            ..Default::default()
        });
        state.remote_selected = "peer".into();
        state.go(Screen::Remote);
        let view = crate::render::remote_workspace(&state);
        assert_eq!(view.devices.len(), 1);
        assert_eq!(view.selected_device, "peer");
        assert!(!view.session_open);
        assert_eq!(state.workspace(), Screen::Remote);
        assert!(!state.can_go_back());
    }

    #[test]
    fn desktop_session_prompt_tracks_the_live_request_and_clears_when_connecting() {
        let mut state = State::new(false, None);
        state.self_info = Some(v1::DeviceInfo {
            state: Some(v1::DeviceState::default()),
            ..Default::default()
        });
        assert!(state.can_restart_desktop());
        let (watch, _) = state.new_watch();
        state.desktop_session = Some(DesktopSession {
            pointer: None,
            held: Default::default(),
            keyboard: false,
            mouse: false,
            jpeg: Vec::new(),
            opened_from: Screen::Remote,
            device: "host".into(),
            id: 3,
            status: String::new(),
            takeover: None,
            _watch: watch,
        });
        assert!(!state.can_update_unattended());
        assert!(!state.can_restart_desktop());
        let occupied = v1::DesktopSessionProgress {
            keyboard: false,
            mouse: false,
            phase: Phase::Occupied as i32,
            takeover: Some(v1::DesktopTakeoverPrompt {
                confirmation: 9,
                controller: "Test viewer".into(),
            }),
        };
        progress(&mut state, 2, occupied.clone());
        assert!(state.desktop_session.as_ref().unwrap().takeover.is_none());
        progress(&mut state, 3, occupied.clone());
        assert_eq!(
            state.desktop_session.as_ref().unwrap().takeover,
            occupied.takeover
        );
        progress(
            &mut state,
            3,
            v1::DesktopSessionProgress {
                keyboard: false,
                mouse: false,
                phase: Phase::Starting as i32,
                takeover: None,
            },
        );
        assert!(state.desktop_session.as_ref().unwrap().takeover.is_none());
        // A mouse-only grant is named, because its key presses are discarded.
        let visible = |mouse, keyboard| v1::DesktopSessionProgress {
            keyboard,
            mouse,
            phase: Phase::Visible as i32,
            takeover: None,
        };
        let viewing = muster_i18n::text(k::desktop_session::VIEWING);
        for (mouse, keyboard, status) in [
            (true, false, keyboard_off_status()),
            (true, true, viewing),
            (false, false, viewing),
        ] {
            progress(&mut state, 3, visible(mouse, keyboard));
            let session = state.desktop_session.as_ref().unwrap();
            assert_eq!(session.status, status);
            assert_eq!((session.mouse, session.keyboard), (mouse, keyboard));
        }
    }
}
