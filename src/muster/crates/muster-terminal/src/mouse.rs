//! VT mouse reports. Coordinates come from the terminal grid, never from
//! desktop sharing. Keep an incomplete gesture local to a single attachment.
use muster_proto::v1::{
    TerminalInputModes,
    terminal_input_modes::{MouseEncoding as Encoding, MouseTracking as Tracking},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Press(Button),
    Release(Button),
    Move(Option<Button>),
    Wheel { up: bool, steps: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Protocol {
    tracking: Tracking,
    encoding: Encoding,
}

impl Protocol {
    pub fn from_modes(modes: TerminalInputModes) -> Option<Self> {
        let tracking = Tracking::try_from(modes.mouse_tracking).ok()?;
        let encoding = Encoding::try_from(modes.mouse_encoding).ok()?;
        if tracking == Tracking::Off || encoding == Encoding::Pixels {
            return None;
        }
        Some(Self { tracking, encoding })
    }

    pub fn drag(self) -> bool {
        matches!(self.tracking, Tracking::Drag | Tracking::Motion)
    }
    pub fn motion(self) -> bool {
        self.tracking == Tracking::Motion
    }
    pub fn wheel(self) -> bool {
        self.tracking != Tracking::PressOnly
    }

    // Convert zero-based cells to one-based ordinates. Never let an
    // overflowing coordinate wrap around or become a control character.
    fn encode(self, code: u8, release: bool, col: u32, row: u32) -> Option<Vec<u8>> {
        let (x, y) = (col.checked_add(1)?, row.checked_add(1)?);
        let code = if release && self.encoding != Encoding::Sgr {
            (code & !3) | 3
        } else {
            code
        };
        Some(match self.encoding {
            Encoding::Classic if x <= 223 && y <= 223 => {
                vec![0x1b, b'[', b'M', code + 32, x as u8 + 32, y as u8 + 32]
            }
            Encoding::Utf8 if x <= 2015 && y <= 2015 => format!(
                "\x1b[M{}{}{}",
                char::from(code + 32),
                char::from_u32(x + 32)?,
                char::from_u32(y + 32)?
            )
            .into_bytes(),
            Encoding::Sgr => {
                let end = if release { 'm' } else { 'M' };
                format!("\x1b[<{code};{x};{y}{end}").into_bytes()
            }
            Encoding::Urxvt => format!("\x1b[{};{x};{y}M", code + 32).into_bytes(),
            _ => return None,
        })
    }
}

#[derive(Default)]
pub struct Gesture {
    held: Option<Button>,
    last: Option<(u32, u32)>,
}

impl Gesture {
    /// Press and release must match. Moving across a cell produces at most
    /// one report, even with a high-resolution pointing device.
    pub fn report(
        &mut self,
        protocol: Protocol,
        action: Action,
        col: u32,
        row: u32,
        alt: bool,
        control: bool,
    ) -> Option<Vec<u8>> {
        let modifiers = if protocol.tracking == Tracking::PressOnly {
            0
        } else {
            8 * u8::from(alt) + 16 * u8::from(control)
        };
        let cell = (col, row);
        let (code, repeat) = match action {
            Action::Press(b) => (b as u8, 1),
            Action::Release(b) if self.held == Some(b) => (b as u8, 1),
            Action::Move(button) if self.last != Some(cell) && self.held == button => {
                match button {
                    Some(b) if protocol.drag() => (32 + b as u8, 1),
                    None if protocol.motion() => (35, 1),
                    _ => return None,
                }
            }
            Action::Wheel { up, steps } if protocol.wheel() && (1..=8).contains(&steps) => {
                (if up { 64 } else { 65 }, steps)
            }
            _ => return None,
        };
        let release = matches!(action, Action::Release(_));
        let bytes = protocol
            .encode(code + modifiers, release, col, row)
            .or_else(|| {
                // A release can cross the classic coordinate limit on a wide
                // grid. End at the last representable cell, never wrap to zero.
                let (x, y) = self.last.filter(|_| release)?;
                protocol.encode(code + modifiers, true, x, y)
            })?;
        match action {
            Action::Press(b) if protocol.tracking != Tracking::PressOnly => {
                self.held = Some(b);
                self.last = Some(cell);
            }
            Action::Release(_) => *self = Self::default(),
            Action::Move(_) => self.last = Some(cell),
            _ => {}
        }
        Some(bytes.repeat(repeat as usize))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grid::Grid;
    use Action::*;
    use Button::*;

    fn protocol(tracking: Tracking, encoding: Encoding) -> Protocol {
        Protocol { tracking, encoding }
    }

    #[test]
    fn vt_mouse_modes_arrive_without_rows_and_clear_on_reset() {
        let mut grid = Grid::new(90, 30);
        let full = grid.full_frame("pty");
        assert!(Protocol::from_modes(full.input_modes.unwrap()).is_none());
        grid.feed(b"\x1b[?1002;10");
        assert!(grid.frame("pty").is_none());
        grid.feed(b"06h");
        let snapshot = grid.snapshot("pty");
        let delta = grid.frame("pty").unwrap();
        assert!(!delta.full && delta.lines.is_empty());
        assert_eq!(snapshot.input_modes, delta.input_modes);
        let read = |f: crate::TerminalFrame| Protocol::from_modes(f.input_modes.unwrap());
        assert_eq!(read(delta), Some(protocol(Tracking::Drag, Encoding::Sgr)));
        grid.feed(b"\x1b[?1002h\x1b[?1000l\x1b[?1005l");
        assert!(grid.frame("pty").is_none());
        grid.feed(b"\x1b[?1003h\x1b[?1006l");
        assert_eq!(
            read(grid.frame("pty").unwrap()),
            Some(protocol(Tracking::Motion, Encoding::Classic))
        );
        grid.feed(b"\x1b[?1016h");
        assert_eq!(read(grid.frame("pty").unwrap()), None);
        grid.feed(b"\x1bc");
        assert_eq!(read(grid.frame("pty").unwrap()), None);
        grid.feed(b"\x1b[?9h");
        assert_eq!(
            read(grid.frame("pty").unwrap()),
            Some(protocol(Tracking::PressOnly, Encoding::Classic))
        );
        grid.feed(b"\x1b[?9l");
        assert_eq!(read(grid.frame("pty").unwrap()), None);
    }

    #[test]
    fn sgr_only_reports_the_live_button_and_distinct_cells() {
        let mut g = Gesture::default();
        let p = protocol(Tracking::Drag, Encoding::Sgr);
        let mut event = |a, x| g.report(p, a, x, 2, true, true);
        assert_eq!(event(Move(None), 1), None);
        assert_eq!(event(Move(Some(Right)), 1), None);
        assert_eq!(event(Press(Right), 0).unwrap(), b"\x1b[<26;1;3M");
        assert_eq!(event(Move(Some(Right)), 0), None);
        assert_eq!(event(Move(Some(Left)), 2), None);
        assert_eq!(event(Move(Some(Right)), 2).unwrap(), b"\x1b[<58;3;3M");
        assert_eq!(event(Release(Left), 1), None);
        assert_eq!(event(Release(Right), 300).unwrap(), b"\x1b[<26;301;3m");
        assert_eq!(event(Release(Right), 1), None);
        assert_eq!(
            event(Wheel { up: true, steps: 2 }, 3).unwrap(),
            b"\x1b[<88;4;3M\x1b[<88;4;3M"
        );
        assert_eq!(
            event(
                Wheel {
                    up: false,
                    steps: 9
                },
                3
            ),
            None
        );
        assert_eq!(
            event(
                Wheel {
                    up: false,
                    steps: 0
                },
                3
            ),
            None
        );
    }

    #[test]
    fn classic_coordinates_never_wrap_and_x10_only_sends_presses() {
        let mut g = Gesture::default();
        let p = protocol(Tracking::Buttons, Encoding::Classic);
        assert_eq!(
            g.report(p, Press(Middle), 222, 0, false, false).unwrap(),
            b"\x1b[M!\xff!"
        );
        assert!(
            g.report(p, Move(Some(Middle)), 1, 0, false, false)
                .is_none()
        );
        assert_eq!(
            g.report(p, Release(Middle), 223, 0, false, false).unwrap(),
            b"\x1b[M#\xff!"
        );
        assert!(g.report(p, Press(Left), 223, 0, false, false).is_none());
        let x = protocol(Tracking::PressOnly, Encoding::Classic);
        assert_eq!(
            g.report(x, Press(Left), 0, 1, true, true).unwrap(),
            b"\x1b[M !\""
        );
        assert!(g.report(x, Release(Left), 0, 1, true, true).is_none());
        assert!(
            g.report(x, Wheel { up: true, steps: 1 }, 0, 1, false, false)
                .is_none()
        );
    }

    #[test]
    fn extended_formats_handle_motion_and_ignore_unknown_modes() {
        let mut g = Gesture::default();
        let p = protocol(Tracking::Motion, Encoding::Urxvt);
        assert_eq!(
            g.report(p, Move(None), 0, 240, false, false).unwrap(),
            b"\x1b[67;1;241M"
        );
        assert_eq!(g.report(p, Move(None), 0, 240, false, false), None);
        let p = protocol(Tracking::Motion, Encoding::Utf8);
        assert_eq!(
            g.report(p, Press(Left), 95, 0, false, false).unwrap(),
            "\x1b[M \u{80}!".as_bytes()
        );
        assert!(
            g.report(p, Move(Some(Left)), 2015, 0, false, false)
                .is_none()
        );
        for (mouse_tracking, mouse_encoding) in [(1000, 999), (999, 1006), (1000, 1016)] {
            assert!(
                Protocol::from_modes(TerminalInputModes {
                    mouse_tracking,
                    mouse_encoding,
                    ..Default::default()
                })
                .is_none()
            );
        }
    }
}
