use super::super::tests::{phone, remote_terminal};
use super::*;

fn attach(state: &mut State) {
    state.screen = Screen::Terminal;
    let mut t = remote_terminal();
    t.source = "pty".into();
    let TerminalKind::Remote { input, .. } = &mut t.kind else {
        unreachable!()
    };
    input.in_flight = Some("busy".into());
    terminals::apply_frame(
        &mut t,
        v1::TerminalFrame {
            full: true,
            cols: 80,
            rows: 24,
            input_modes: Some(v1::TerminalInputModes {
                mouse_tracking: 1002,
                mouse_encoding: 1006,
                ..Default::default()
            }),
            ..Default::default()
        },
    );
    state.terminal = Some(t);
    sync(state);
}
fn pending(state: &State) -> &[u8] {
    let TerminalKind::Remote { input, .. } = &state.terminal.as_ref().unwrap().kind else {
        unreachable!()
    };
    assert!(!input.stopped);
    &input.pending
}
fn view(state: &State) -> Option<app::TerminalMouseView> {
    crate::render::view_model(state).terminal.unwrap().mouse
}
fn event(token: u64, kind: Kind, button: Input) -> app::TerminalMouseAction {
    app::TerminalMouseAction {
        token,
        kind: kind as i32,
        button: button as i32,
        column: 1,
        row: 2,
        ..Default::default()
    }
}

#[tokio::test]
async fn gestures_are_typed_bounded_and_ordered_in_the_keyboard_queue() {
    let (_dir, ctx, mut state) = phone().await;
    attach(&mut state);
    let v = view(&state).unwrap();
    assert!(v.sending && v.drag && !v.motion && v.wheel);
    let press = event(v.token, Kind::Press, Input::Left);
    for bad in [
        app::TerminalMouseAction { token: 0, ..press },
        app::TerminalMouseAction {
            column: 80,
            ..press
        },
        app::TerminalMouseAction { row: 24, ..press },
        app::TerminalMouseAction {
            button: 99,
            ..press
        },
        app::TerminalMouseAction { kind: 99, ..press },
        app::TerminalMouseAction {
            steps: 9,
            ..event(v.token, Kind::WheelDown, Input::None)
        },
        event(v.token, Kind::Move, Input::Left),
    ] {
        action(&mut state, &ctx, bad);
    }
    assert!(pending(&state).is_empty());
    action(&mut state, &ctx, press);
    sync(&mut state);
    let drag = app::TerminalMouseAction {
        column: 3,
        kind: Kind::Move as i32,
        ..press
    };
    action(&mut state, &ctx, drag);
    action(&mut state, &ctx, drag);
    terminals::terminal_input(&mut state, &ctx, b"a".to_vec());
    action(
        &mut state,
        &ctx,
        app::TerminalMouseAction {
            kind: Kind::Release as i32,
            ..drag
        },
    );
    action(
        &mut state,
        &ctx,
        app::TerminalMouseAction {
            steps: 2,
            ..event(v.token, Kind::WheelDown, Input::None)
        },
    );
    assert_eq!(
        pending(&state),
        b"\x1b[<0;2;3M\x1b[<32;4;3Ma\x1b[<0;4;3m\x1b[<65;2;3M\x1b[<65;2;3M"
    );
    ctx.backend.shutdown().await;
}

#[tokio::test]
async fn local_override_survives_mode_changes_and_expires_on_detach() {
    let (_dir, ctx, mut state) = phone().await;
    attach(&mut state);
    let token = view(&state).unwrap().token;
    action(
        &mut state,
        &ctx,
        event(token, Kind::SelectLocally, Input::None),
    );
    action(
        &mut state,
        &ctx,
        event(token, Kind::SendToProgram, Input::None),
    );
    let local = view(&state).unwrap();
    assert_ne!(local.token, token);
    assert!(!local.sending);
    action(
        &mut state,
        &ctx,
        event(local.token, Kind::Press, Input::Right),
    );
    assert!(pending(&state).is_empty());
    let modes = state.terminal.as_ref().unwrap().input_modes();
    for input_modes in [None, modes] {
        terminals::apply_frame(
            state.terminal.as_mut().unwrap(),
            v1::TerminalFrame {
                input_modes,
                ..Default::default()
            },
        );
        sync(&mut state);
        assert_eq!(view(&state).map(|v| v.sending), input_modes.map(|_| false));
    }
    let fresh = view(&state).unwrap().token;
    action(
        &mut state,
        &ctx,
        event(fresh, Kind::SendToProgram, Input::None),
    );
    let live = view(&state).unwrap();
    assert!(live.sending);
    assert_ne!(live.token, fresh);
    attach(&mut state);
    action(
        &mut state,
        &ctx,
        event(live.token, Kind::Press, Input::Left),
    );
    assert!(pending(&state).is_empty());
    ctx.backend.shutdown().await;
}

#[tokio::test]
async fn resize_background_and_review_revoke_the_gesture() {
    let (_dir, ctx, mut state) = phone().await;
    attach(&mut state);
    let token = view(&state).unwrap().token;
    let press = event(token, Kind::Press, Input::Left);
    state.terminal.as_mut().unwrap().cols += 1;
    action(&mut state, &ctx, press);
    sync(&mut state);
    action(&mut state, &ctx, press);
    let before = view(&state).unwrap().token;
    assert_ne!(token, before);
    state.foreground = false;
    sync(&mut state);
    assert!(state.terminal.as_ref().unwrap().mouse.view().is_none());
    state.foreground = true;
    sync(&mut state);
    action(&mut state, &ctx, event(before, Kind::Press, Input::Left));
    let live = view(&state).unwrap().token;
    state.terminal.as_mut().unwrap().paste_review = Some(Default::default());
    sync(&mut state);
    assert!(view(&state).is_none());
    state.terminal.as_mut().unwrap().paste_review = None;
    sync(&mut state);
    action(&mut state, &ctx, event(live, Kind::Press, Input::Left));
    assert!(pending(&state).is_empty());
    ctx.backend.shutdown().await;
}
