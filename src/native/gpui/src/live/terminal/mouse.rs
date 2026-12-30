//! Map window positions to cells on the painted grid. AppCore decides
//! whether the active application can receive a report and encodes it.
use super::*;
use app::{
    TerminalMouseAction as Event, TerminalMouseView as View,
    terminal_mouse_action::{Button as Input, Kind},
};

#[derive(Default)]
pub(super) struct Pointer {
    token: Option<u64>,
    held: Option<Input>,
    remainder: f32,
}

impl Pointer {
    pub(super) fn sync(&mut self, mode: Option<View>) {
        let token = mode.map(|m| m.token);
        if self.token != token {
            *self = Self {
                token,
                ..Default::default()
            };
        }
    }

    fn ticks(&mut self, delta: ScrollDelta, height: f32) -> i32 {
        let lines = match delta {
            ScrollDelta::Lines(p) => p.y,
            ScrollDelta::Pixels(p) => f32::from(p.y) / height,
        };
        if !lines.is_finite() || lines == 0. {
            return 0;
        }
        if self.remainder.signum() != lines.signum() {
            self.remainder = 0.;
        }
        let total = self.remainder + lines;
        self.remainder = total.fract();
        total.clamp(-8., 8.) as i32
    }
}

pub(super) fn toggle(mode: View, cx: &Context<Desktop>) -> Button {
    let (label, kind) = if mode.sending {
        (t("Select text", "本地选取"), Kind::SelectLocally)
    } else {
        (t("Send mouse", "发送鼠标"), Kind::SendToProgram)
    };
    action(
        "terminal-mouse",
        label,
        It::TerminalMouse(Event {
            token: mode.token,
            kind: kind as i32,
            ..Default::default()
        }),
        cx,
    )
}

fn button(b: MouseButton) -> Option<Input> {
    match b {
        MouseButton::Left => Some(Input::Left),
        MouseButton::Right => Some(Input::Right),
        MouseButton::Middle => Some(Input::Middle),
        MouseButton::Navigate(_) => None,
    }
}

fn at(v: View, (row, column): (u32, u32), modifiers: Modifiers) -> Event {
    Event {
        token: v.token,
        row,
        column,
        alt: modifiers.alt,
        control: modifiers.control,
        ..Default::default()
    }
}

impl Desktop {
    fn mouse_grid(&self) -> Option<(View, selection::Geometry)> {
        let v = self.vm.terminal.as_ref()?.mouse.filter(|m| m.sending)?;
        Some((v, self.term.surface.geometry.get()?))
    }

    pub(super) fn pointer_down(
        &mut self,
        e: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(b) = button(e.button) else { return };
        let Some((v, g)) = self
            .mouse_grid()
            .filter(|_| !e.modifiers.shift && !e.modifiers.platform)
        else {
            if b == Input::Left && self.term.pointer.held.is_none() {
                self.select_start(e, w, cx);
            }
            return;
        };
        if !g.inside(e.position) || self.term.selection.dragging || self.term.pointer.held.is_some()
        {
            return;
        }
        self.term.focus.focus(w, cx);
        self.term.selection = Default::default();
        self.term.pointer.held = Some(b);
        self.dispatch(
            It::TerminalMouse(Event {
                kind: Kind::Press as i32,
                button: b as i32,
                ..at(v, g.cell(e.position), e.modifiers)
            }),
            cx,
        );
        cx.notify();
    }

    pub(super) fn pointer_up(&mut self, e: &MouseUpEvent, w: &mut Window, cx: &mut Context<Self>) {
        if e.button == MouseButton::Left && self.term.selection.dragging {
            self.select_end(e, w, cx);
            return;
        }
        let Some(b) = button(e.button) else { return };
        if self.term.pointer.held != Some(b) {
            return;
        }
        self.term.pointer.held = None;
        if let Some((v, g)) = self.mouse_grid() {
            // End the press even if Shift was pressed or the pointer left the grid.
            self.dispatch(
                It::TerminalMouse(Event {
                    kind: Kind::Release as i32,
                    button: b as i32,
                    ..at(v, g.cell(e.position), e.modifiers)
                }),
                cx,
            );
        }
    }

    pub(super) fn pointer_move(
        &mut self,
        e: &MouseMoveEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.term.selection.dragging {
            self.select_move(e.position, e.pressed_button != Some(MouseButton::Left), cx);
            return;
        }
        let Some((v, g)) = self.mouse_grid() else {
            return;
        };
        if e.modifiers.shift || e.modifiers.platform || !g.inside(e.position) {
            return;
        }
        let b = match (self.term.pointer.held, e.pressed_button) {
            (Some(held), Some(b)) if v.drag && button(b) == Some(held) => held,
            (None, None) if v.motion && self.term.focus.is_focused(w) && w.is_window_active() => {
                Input::None
            }
            _ => return,
        };
        self.dispatch(
            It::TerminalMouse(Event {
                kind: Kind::Move as i32,
                button: b as i32,
                ..at(v, g.cell(e.position), e.modifiers)
            }),
            cx,
        );
    }

    pub(super) fn pointer_scroll(
        &mut self,
        e: &ScrollEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((v, g)) = self.mouse_grid() else {
            return;
        };
        if !v.wheel
            || self.term.selection.dragging
            || e.modifiers.shift
            || e.modifiers.platform
            || !g.inside(e.position)
        {
            return;
        }
        let ticks = self.term.pointer.ticks(e.delta, g.lh);
        w.prevent_default();
        cx.stop_propagation();
        if ticks != 0 {
            self.dispatch(
                It::TerminalMouse(Event {
                    kind: (if ticks > 0 {
                        Kind::WheelUp
                    } else {
                        Kind::WheelDown
                    }) as i32,
                    steps: ticks.unsigned_abs(),
                    ..at(v, g.cell(e.position), e.modifiers)
                }),
                cx,
            );
        }
    }
}
