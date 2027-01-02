//! A pointer gesture is valid for one live attachment, geometry and VT
//! protocol. Ordinary cell/cursor updates keep the same token while dragging.
use super::*;
use crate::state::next_content_revision;
use app::terminal_mouse_action::{Button as Input, Kind};
use muster_terminal::mouse::{Action, Button, Gesture, Protocol};

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key {
    attach: u64,
    cols: u32,
    rows: u32,
    protocol: Protocol,
}

#[derive(Default)]
pub(crate) struct Mouse {
    key: Option<Key>,
    token: u64,
    local: bool,
    gesture: Gesture,
}

impl Mouse {
    fn reset(&mut self) {
        self.token = next_content_revision();
        self.gesture = Gesture::default();
    }

    pub(crate) fn view(&self) -> Option<app::TerminalMouseView> {
        let protocol = self.key?.protocol;
        Some(app::TerminalMouseView {
            token: self.token,
            sending: !self.local,
            drag: protocol.drag(),
            motion: protocol.motion(),
            wheel: protocol.wheel(),
        })
    }
}

fn key(state: &State) -> Option<Key> {
    let attach = terminal_history::token(state);
    let t = state.terminal.as_ref()?;
    if attach == 0 || !t.accepts_input() || t.cols == 0 || t.rows == 0 {
        return None;
    }
    Some(Key {
        attach,
        cols: t.cols,
        rows: t.rows,
        protocol: Protocol::from_modes(t.input_modes()?)?,
    })
}

pub(crate) fn sync(state: &mut State) {
    let current = key(state);
    if let Some(t) = &mut state.terminal
        && t.mouse.key != current
    {
        t.mouse.key = current;
        t.mouse.reset();
    }
}

pub(super) fn action(state: &mut State, ctx: &Ctx, a: app::TerminalMouseAction) {
    let (Some(current), Ok(kind), Ok(input)) = (
        key(state),
        Kind::try_from(a.kind),
        Input::try_from(a.button),
    ) else {
        return;
    };
    let Some(t) = state.terminal.as_mut() else {
        return;
    };
    let mouse = &mut t.mouse;
    if a.token == 0 || a.token != mouse.token || mouse.key != Some(current) {
        return;
    }
    let button = match input {
        Input::None => None,
        Input::Left => Some(Button::Left),
        Input::Middle => Some(Button::Middle),
        Input::Right => Some(Button::Right),
    };
    let action = match (kind, button, a.steps) {
        (Kind::SelectLocally | Kind::SendToProgram, None, 0) => {
            let local = kind == Kind::SelectLocally;
            if mouse.local != local {
                mouse.local = local;
                mouse.reset();
            }
            return;
        }
        (Kind::Press, Some(b), 0) => Action::Press(b),
        (Kind::Release, Some(b), 0) => Action::Release(b),
        (Kind::Move, b, 0) => Action::Move(b),
        (Kind::WheelUp | Kind::WheelDown, None, steps) => Action::Wheel {
            up: kind == Kind::WheelUp,
            steps,
        },
        _ => return,
    };
    if !mouse.local
        && a.column < current.cols
        && a.row < current.rows
        && let Some(bytes) =
            mouse
                .gesture
                .report(current.protocol, action, a.column, a.row, a.alt, a.control)
    {
        terminals::terminal_input(state, ctx, bytes);
    }
}

#[cfg(test)]
mod tests;
