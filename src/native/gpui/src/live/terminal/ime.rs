//! A text service edits only the pending composition. A terminal is a byte
//! stream, so already delivered text and the host's cells are never editable.
use super::*;
use std::{cell::RefCell, ops::Range, rc::Weak};

#[cfg(test)]
mod tests;

pub(super) fn token(vm: &app::ViewModel) -> Option<u64> {
    let t = vm.terminal.as_ref()?;
    (t.history_token != 0
        && t.can_paste
        && !t.ended
        && t.history.is_none()
        && t.paste_review.is_none())
    .then_some(t.history_token)
}

#[derive(Default)]
pub(in crate::live) struct Composition(Rc<RefCell<Marked>>);

impl Composition {
    pub(in crate::live) fn cancel(&mut self) {
        // A previously painted handler must not type after blur and refocus.
        *self = Self::default();
    }

    pub(super) fn active(&self) -> bool {
        !self.0.borrow().text.is_empty()
    }

    pub(super) fn handler(
        &self,
        token: u64,
        focus: FocusHandle,
        root: WeakEntity<Desktop>,
    ) -> Handler {
        Handler {
            token,
            focus,
            root,
            marked: Rc::downgrade(&self.0),
        }
    }
}

#[derive(Default)]
struct Marked {
    text: String,
    selection: Range<usize>,
    caret: Bounds<Pixels>,
    layout: Option<ShapedLine>,
}

// Reject edits that split a surrogate pair or reach outside the composition.
fn byte(text: &str, offset: usize) -> Option<usize> {
    if text.is_ascii() {
        return (offset <= text.len()).then_some(offset);
    }
    let mut units = 0;
    for (i, c) in text.char_indices() {
        if units == offset {
            return Some(i);
        }
        units += c.len_utf16();
    }
    (units == offset).then_some(text.len())
}

fn bytes(text: &str, range: Range<usize>) -> Option<Range<usize>> {
    (range.start <= range.end).then_some(byte(text, range.start)?..byte(text, range.end)?)
}

impl Marked {
    fn replace(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        select: Option<Range<usize>>,
    ) -> bool {
        let offset = range.as_ref().map_or(0, |r| r.start);
        let range = match range {
            None => 0..self.text.len(),
            Some(r) => {
                let Some(b) = bytes(&self.text, r) else {
                    return false;
                };
                b
            }
        };
        self.text.replace_range(range, text);
        let selection = select
            .filter(|r| bytes(text, r.clone()).is_some())
            .unwrap_or_else(|| {
                let end = text.encode_utf16().count();
                end..end
            });
        self.selection = selection.start + offset..selection.end + offset;
        self.layout = None;
        true
    }

    fn clear(&mut self) {
        self.text.clear();
        self.selection = 0..0;
        self.layout = None;
    }

    fn paint(
        &mut self,
        bounds: Bounds<Pixels>,
        caret: Bounds<Pixels>,
        w: &mut Window,
        cx: &mut App,
    ) {
        self.caret = caret;
        if self.text.is_empty() {
            return;
        }
        let height = caret.size.height.max(px(17.)).min(bounds.size.height);
        let run = TextRun {
            len: self.text.len(),
            font: font(".SystemUIFont"),
            color: rgb(0x102b2d).into(),
            background_color: None,
            underline: Some(UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            }),
            strikethrough: None,
        };
        let line =
            w.text_system()
                .shape_line(self.text.clone().into(), height * 0.78, &[run], None);
        let selected = bytes(&self.text, self.selection.clone()).unwrap_or_default();
        let x = line.x_for_index(selected.end);
        let pad = px(3.);
        let width = (line.width + pad * 2.).min(bounds.size.width);
        let left = caret
            .origin
            .x
            .min(bounds.right() - width)
            .max(bounds.left());
        let top = caret
            .origin
            .y
            .min(bounds.bottom() - height)
            .max(bounds.top());
        let panel = Bounds::new(point(left, top), size(width, height));
        let shift = (x + pad * 2. - width).max(px(0.));
        let origin = panel.origin + point(pad - shift, px(0.));
        w.paint_quad(fill(panel, rgb(0xe1f6ef)));
        let start = line.x_for_index(selected.start);
        if start < x {
            w.paint_quad(fill(
                Bounds::new(origin + point(start, px(0.)), size(x - start, height)),
                rgb(0x9cdcc9),
            ));
        }
        let _ = line.paint(origin, height, TextAlign::Left, None, w, cx);
        w.paint_quad(fill(
            Bounds::new(origin + point(x, px(0.)), size(px(1.), height)),
            rgb(ACCENT),
        ));
        self.caret = Bounds::new(origin, size(px(1.), height));
        self.layout = Some(line);
    }
}

pub(super) struct Handler {
    token: u64,
    focus: FocusHandle,
    root: WeakEntity<Desktop>,
    marked: Weak<RefCell<Marked>>,
}

impl Handler {
    pub(super) fn paint(
        self,
        bounds: Bounds<Pixels>,
        caret: Bounds<Pixels>,
        w: &mut Window,
        cx: &mut App,
    ) {
        let Some(marked) = self.current(w) else {
            return;
        };
        marked.borrow_mut().paint(bounds, caret, w, cx);
        w.handle_input(&self.focus.clone(), self, cx);
    }

    fn current(&self, w: &Window) -> Option<Rc<RefCell<Marked>>> {
        if !self.focus.is_focused(w) || !w.is_window_active() {
            return None;
        }
        self.marked.upgrade()
    }

    fn changed(&self, cx: &mut App) {
        let _ = self.root.update(cx, |_, cx| cx.notify());
    }
}

impl InputHandler for Handler {
    fn prefers_ime_for_printable_keys(&mut self, _: &mut Window, _: &mut App) -> bool {
        true
    }

    fn apple_press_and_hold_enabled(&mut self) -> bool {
        false
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        w: &mut Window,
        _: &mut App,
    ) -> Option<UTF16Selection> {
        let marked = self.current(w)?;
        Some(UTF16Selection {
            range: marked.borrow().selection.clone(),
            reversed: false,
        })
    }

    fn marked_text_range(&mut self, w: &mut Window, _: &mut App) -> Option<Range<usize>> {
        let marked = self.current(w)?;
        let len = marked.borrow().text.encode_utf16().count();
        (len > 0).then_some(0..len)
    }

    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        w: &mut Window,
        _: &mut App,
    ) -> Option<String> {
        let marked = self.current(w)?;
        let m = marked.borrow();
        let slice = bytes(&m.text, range.clone())?;
        *adjusted = Some(range);
        Some(m.text[slice].to_owned())
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut App,
    ) {
        let Some(marked) = self.current(w) else {
            return;
        };
        let mut m = marked.borrow_mut();
        if text.is_empty()
            || text.len() > 4096
            || text.chars().any(char::is_control)
            || !m.replace(range, text, selected)
            || m.text.len() > 4096
        {
            m.clear();
        }
        drop(m);
        self.changed(cx);
    }

    fn unmark_text(&mut self, w: &mut Window, cx: &mut App) {
        if let Some(marked) = self.current(w) {
            marked.borrow_mut().clear();
            self.changed(cx);
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        w: &mut Window,
        cx: &mut App,
    ) {
        let Some(marked) = self.current(w) else {
            return;
        };
        let mut m = marked.borrow_mut();
        let commit = !text.is_empty() && m.replace(range, text, None);
        let text = std::mem::take(&mut m.text);
        m.clear();
        drop(m);
        let _ = self.root.update(cx, |d, cx| {
            if commit {
                d.dispatch(
                    It::TerminalCommit(app::TerminalCommit {
                        token: self.token,
                        text,
                    }),
                    cx,
                );
            }
            cx.notify();
        });
    }

    fn paste(&mut self, item: ClipboardItem, w: &mut Window, cx: &mut App) {
        let Some(marked) = self.current(w) else {
            return;
        };
        if marked.borrow().text.is_empty()
            && let Some(text) = item.text()
        {
            let _ = self.root.update(cx, |d, cx| {
                d.dispatch(
                    It::TerminalPasteAction(app::TerminalPasteAction {
                        token: self.token,
                        edit: Some(app::terminal_paste_action::Edit::Prepare(text)),
                    }),
                    cx,
                );
            });
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        w: &mut Window,
        _: &mut App,
    ) -> Option<Bounds<Pixels>> {
        let marked = self.current(w)?;
        let m = marked.borrow();
        let mut rect = m.caret;
        if let Some(line) = &m.layout {
            let range = bytes(&m.text, range)?;
            let start = line.x_for_index(range.start);
            rect.origin.x += start;
            rect.size.width = (line.x_for_index(range.end) - start).max(px(1.));
        }
        Some(rect)
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        w: &mut Window,
        _: &mut App,
    ) -> Option<usize> {
        let marked = self.current(w)?;
        let m = marked.borrow();
        let line = m.layout.as_ref()?;
        let i = line.closest_index_for_x(p.x - m.caret.origin.x);
        Some(m.text.get(..i)?.encode_utf16().count())
    }
}
