//! Select only what the user can see. Both the overlay and the clipboard
//! use the cell widths supplied with the frame, including combining marks.
use super::*;
use muster_proto::v1::TerminalLine;

type Position = (u32, u32); // row, column
#[derive(Clone, Copy)]
pub(super) struct Geometry {
    pub origin: Point<Pixels>,
    pub cw: f32,
    pub lh: f32,
    pub cols: u32,
    pub rows: u32,
}
impl Geometry {
    pub(super) fn inside(self, position: Point<Pixels>) -> bool {
        let p = position - self.origin;
        (0.0..self.cw * self.cols as f32).contains(&f32::from(p.x))
            && (0.0..self.lh * self.rows as f32).contains(&f32::from(p.y))
    }
    pub(super) fn cell(self, position: Point<Pixels>) -> Position {
        let p = position - self.origin;
        (
            ((f32::from(p.y) / self.lh).floor() as u32).min(self.rows.saturating_sub(1)),
            ((f32::from(p.x) / self.cw).floor() as u32).min(self.cols.saturating_sub(1)),
        )
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Selection {
    start: Option<Position>,
    end: Option<Position>,
    pub(super) dragging: bool,
}

impl Selection {
    pub fn active(self) -> bool {
        self.end.is_some()
    }
    fn ordered_endpoints(self) -> Option<(Position, Position)> {
        let a = self.start?;
        let b = self.end?;
        Some((a.min(b), a.max(b)))
    }
    fn columns(self, index: u32, cols: u32) -> Option<(u32, u32)> {
        let (start, end) = self.ordered_endpoints()?;
        if index < start.0 || index > end.0 {
            return None;
        }
        let first = if index == start.0 { start.1 } else { 0 };
        let limit = if index == end.0 {
            (end.1 + 1).min(cols)
        } else {
            cols
        };
        (first < limit).then_some((first, limit))
    }
    pub fn highlight(self, line: &TerminalLine, cols: u32) -> Option<(u32, u32)> {
        let (mut first, mut limit) = self.columns(line.index, cols)?;
        let mut x = 0;
        for &width in &line.cell_widths {
            if x >= limit {
                break;
            }
            let next = x + u32::from(width.min(2));
            if x < first && first < next {
                first = x
            }
            if x < limit && limit < next {
                limit = next.min(cols)
            }
            x = next;
        }
        Some((first, limit))
    }
    fn text(self, v: &app::TerminalView) -> Option<String> {
        let (start, end) = self.ordered_endpoints()?;
        let mut output = String::new();
        let lines: std::collections::BTreeMap<_, _> =
            v.lines.iter().map(|l| (l.index, l)).collect();
        for i in (start.0..=end.0).take(v.rows.min(4096) as usize) {
            if i > start.0 {
                output.push('\n')
            }
            let Some(line) = lines.get(&i) else { continue };
            let Some((first, limit)) = self.columns(i, v.cols.min(4096)) else {
                continue;
            };
            let mut x = 0;
            let mut include = false;
            for (n, ch) in line.text.chars().enumerate() {
                let width = u32::from(line.cell_widths.get(n).copied().unwrap_or(1).min(2));
                if width > 0 {
                    if x >= limit || x + width > v.cols {
                        break;
                    }
                    include = x < limit && x + width > first;
                    x += width;
                }
                if include {
                    output.push(if ch.is_control() { ' ' } else { ch })
                }
            }
        }
        (!output.is_empty()).then_some(output)
    }
}

impl Desktop {
    pub(super) fn select_start(
        &mut self,
        event: &MouseDownEvent,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.term.focus.focus(w, cx);
        let Some(g) = self.term.surface.geometry.get() else {
            return;
        };
        let here = g.cell(event.position);
        self.term.selection = if event.click_count >= 2 {
            Selection {
                start: Some((here.0, 0)),
                end: Some((here.0, g.cols.saturating_sub(1))),
                dragging: false,
            }
        } else {
            Selection {
                start: Some(here),
                dragging: true,
                ..Default::default()
            }
        };
        cx.notify()
    }
    pub(super) fn select_move(
        &mut self,
        pos: Point<Pixels>,
        released: bool,
        cx: &mut Context<Self>,
    ) {
        let s = &mut self.term.selection;
        if !s.dragging {
            return;
        }
        s.dragging = !released;
        if let Some(g) = self.term.surface.geometry.get() {
            let end = Some(g.cell(pos));
            if end != s.end && (end != s.start || s.end.is_some()) {
                s.end = end;
                cx.notify()
            }
        }
    }
    pub(super) fn select_end(
        &mut self,
        event: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_move(event.position, true, cx)
    }
    pub(super) fn copy_cells(&self, cx: &mut Context<Self>) {
        if let Some(text) = self
            .vm
            .terminal
            .as_ref()
            .and_then(|v| self.term.selection.text(v))
        {
            cx.write_to_clipboard(ClipboardItem::new_string(text))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Selection, TerminalLine, app};
    #[test]
    fn reverse_selection_keeps_whole_wide_characters_combining_marks_and_sparse_rows() {
        let v = app::TerminalView {
            rows: 3,
            cols: 9,
            lines: vec![
                TerminalLine {
                    index: 0,
                    text: "a界e\u{301}".into(),
                    cell_widths: vec![1, 2, 1, 0],
                    ..Default::default()
                },
                TerminalLine {
                    index: 2,
                    text: "xyz界z".into(),
                    cell_widths: vec![1, 1, 1, 2, 1],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let selection = Selection {
            start: Some((2, 3)),
            end: Some((0, 2)),
            dragging: false,
        };
        assert_eq!(selection.text(&v).unwrap(), "界e\u{301}\n\nxyz界");
        assert_eq!(selection.highlight(&v.lines[0], 9), Some((1, 9)));
        assert_eq!(selection.highlight(&v.lines[1], 9), Some((0, 5)));
        assert!(Selection::default().text(&v).is_none());
    }
}
