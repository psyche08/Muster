use super::*;
use std::{collections::BTreeSet, time::Instant};
use v1::desktop_keyboard::{Input, Stroke};

// Match GPUI's centered ObjectFit::Contain, including letterbox bars.
fn coordinates(
    bounds: Bounds<Pixels>,
    size: (u32, u32),
    p: Point<Pixels>,
    clamp: bool,
) -> Option<(u32, u32)> {
    let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    if w < 2. || h < 2. || size.0 == 0 || size.1 == 0 {
        return None;
    }
    let scale = (w / size.0 as f32).min(h / size.1 as f32);
    let axis = |pos: Pixels, total: f32, pixels: u32| {
        let len = scale * pixels as f32;
        let pos = f32::from(pos) - (total - len) / 2.;
        if !pos.is_finite() || len < 2. || (!clamp && !(0.0..len).contains(&pos)) {
            return None;
        }
        Some(((pos / (len - 1.)).clamp(0., 1.) * 65535.).round() as u32)
    };
    Some((
        axis(p.x - bounds.origin.x, w, size.0)?,
        axis(p.y - bounds.origin.y, h, size.1)?,
    ))
}

pub(super) struct Controls {
    send: Box<dyn Fn(Action)>,
    pub(super) bounds: Option<Bounds<Pixels>>,
    pub(super) size: (u32, u32),
    keyboard: bool,
    captured: bool,
    mouse: bool,
    drag: Option<(u32, u32)>,
    moved: Option<Instant>,
    remainder: f32,
    held: BTreeSet<u32>,
    mask: u32,
}

impl Controls {
    pub(super) fn new(send: impl Fn(Action) + 'static) -> Self {
        Self {
            send: Box::new(send),
            bounds: None,
            size: (0, 0),
            keyboard: false,
            captured: false,
            mouse: false,
            drag: None,
            moved: None,
            remainder: 0.,
            held: Default::default(),
            mask: 0,
        }
    }

    pub(super) fn grant(&mut self, mouse: bool, keyboard: bool) {
        if (mouse, keyboard) != (self.mouse, self.keyboard) {
            self.release();
            self.mouse = mouse;
            self.keyboard = keyboard;
        }
    }

    pub(super) fn release(&mut self) {
        if let Some(at) = self.drag.take() {
            self.emit(Kind::DragEnd, at, 0);
        }
        for code in std::mem::take(&mut self.held) {
            self.stroke(code, false);
        }
        self.modifiers(Modifiers::default());
        self.captured = false;
        self.remainder = 0.;
        self.moved = None;
    }

    fn emit(&self, kind: Kind, (x, y): (u32, u32), scroll: i32) {
        (self.send)(Action::Pointer(v1::DesktopPointer {
            session: 0,
            kind: kind as i32,
            x,
            y,
            scroll,
        }));
    }

    pub(super) fn pointer(&mut self, p: Point<Pixels>, kind: Kind, delta: i32) -> bool {
        let Some(b) = self.bounds else { return false };
        let Some(at) = coordinates(b, self.size, p, self.drag.is_some()) else {
            return false;
        };
        if !self.captured && kind != Kind::DragStart {
            return false;
        }
        if self.mouse {
            if matches!(kind, Kind::DragStart | Kind::DragMove) {
                self.drag = Some(at);
            }
            self.emit(kind, at, delta);
        }
        self.mouse || self.keyboard
    }

    pub(super) fn press(&mut self, p: Point<Pixels>) -> bool {
        let grab = self.drag.is_none() && self.pointer(p, Kind::DragStart, 0);
        self.captured |= grab;
        grab
    }

    pub(super) fn end(&mut self, p: Point<Pixels>) {
        if let Some(last) = self.drag.take() {
            let at = self
                .bounds
                .and_then(|b| coordinates(b, self.size, p, true))
                .unwrap_or(last);
            self.emit(Kind::DragEnd, at, 0);
        }
    }

    pub(super) fn motion(&mut self, p: Point<Pixels>) {
        if !self.mouse
            || self
                .moved
                .is_some_and(|t| t.elapsed() < Duration::from_millis(50))
        {
            return;
        }
        let kind = if self.drag.is_some() {
            Kind::DragMove
        } else {
            Kind::Move
        };
        if self.pointer(p, kind, 0) {
            self.moved = Some(Instant::now());
        }
    }

    pub(super) fn wheel(&mut self, p: Point<Pixels>, delta: ScrollDelta) {
        if !self.captured
            || !self.mouse
            || self
                .bounds
                .and_then(|b| coordinates(b, self.size, p, false))
                .is_none()
        {
            return;
        }
        let d = match delta {
            ScrollDelta::Lines(p) => p.y,
            ScrollDelta::Pixels(p) => f32::from(p.y) / 24.,
        };
        if !d.is_finite() || d == 0. {
            return;
        }
        if self.remainder.signum() != d.signum() {
            self.remainder = 0.;
        }
        let total = self.remainder + d;
        self.remainder = total.fract();
        let steps = total.clamp(-12., 12.) as i32;
        if steps != 0 {
            self.pointer(p, Kind::Scroll, steps);
        }
    }

    fn stroke(&self, code: u32, down: bool) {
        (self.send)(Action::Keyboard(v1::DesktopKeyboard {
            session: 0,
            input: Some(Input::Stroke(Stroke {
                code,
                down,
                modifiers: self.mask,
            })),
        }));
    }

    pub(super) fn typing(&self) -> bool {
        self.keyboard && self.captured
    }

    pub(super) fn modifiers(&mut self, m: Modifiers) {
        if !self.typing() {
            return;
        }
        for (held, bit, code) in [
            (m.shift, 1, 0xa0),
            (m.control, 2, 0xa2),
            (m.alt, 4, 0xa4),
            (m.platform, 8, 0x5b),
        ] {
            if (self.mask & bit != 0) != held {
                self.mask ^= bit;
                self.stroke(code, held);
            }
        }
    }

    pub(super) fn key(&mut self, k: &Keystroke, down: bool) {
        if !self.typing() {
            return;
        }
        self.modifiers(k.modifiers);
        let Some(code) = virtual_key(&k.key) else {
            return;
        };
        let changed = if down {
            self.held.insert(code)
        } else {
            self.held.remove(&code)
        };
        if changed {
            self.stroke(code, down);
        }
    }
}

fn virtual_key(key: &str) -> Option<u32> {
    if let [b] = key.as_bytes()
        && b.is_ascii_alphanumeric()
    {
        return Some(u32::from(b.to_ascii_uppercase()));
    }
    if let Some(f) = key
        .strip_prefix('f')
        .and_then(|s| s.parse::<u32>().ok())
        .filter(|n| (1..=24).contains(n))
    {
        return Some(0x6f + f);
    }
    Some(match key {
        "backspace" => 8,
        "tab" => 9,
        "enter" | "return" => 13,
        "escape" => 27,
        "space" | " " => 32,
        "pageup" => 33,
        "pagedown" => 34,
        "end" => 35,
        "home" => 36,
        "left" => 37,
        "up" => 38,
        "right" => 39,
        "down" => 40,
        "insert" => 45,
        "delete" => 46,
        ";" | ":" => 0xba,
        "=" | "+" => 0xbb,
        "," | "<" => 0xbc,
        "-" | "_" => 0xbd,
        "." | ">" => 0xbe,
        "/" | "?" => 0xbf,
        "`" | "~" => 0xc0,
        "[" | "{" => 0xdb,
        "\\" | "|" => 0xdc,
        "]" | "}" => 0xdd,
        "'" | "\"" => 0xde,
        _ => return None,
    })
}
