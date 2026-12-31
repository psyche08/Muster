//! Linux GPUI rendering and local focus. The session-specific input sink
//! always goes through AppCore's current device, grant and lease checks.
use super::*;
use crate::bridge::linux_video::Frame;
use std::{cell::RefCell, sync::Arc};
use v1::desktop_pointer::Kind;

mod input;
use input::Controls;

pub(super) struct Surface {
    pub(super) session: u64,
    controls: Rc<RefCell<Controls>>,
    focus: FocusHandle,
    _blur: Subscription,
    image: Option<Arc<RenderImage>>,
}

impl Surface {
    pub(super) fn new(
        session: u64,
        send: impl Fn(Action) + 'static,
        w: &mut Window,
        cx: &mut Context<Desktop>,
    ) -> Self {
        let focus = cx.focus_handle();
        let controls = Rc::new(RefCell::new(Controls::new(send)));
        let weak = Rc::downgrade(&controls);
        let blur = cx.on_blur(&focus, w, move |_, _, _| {
            if let Some(input) = weak.upgrade() {
                input.borrow_mut().release();
            }
        });
        Self {
            session,
            controls,
            focus,
            _blur: blur,
            image: None,
        }
    }

    pub(super) fn release(&self) {
        self.controls.borrow_mut().release();
    }

    pub(super) fn grant(&self, mouse: bool, keyboard: bool) {
        self.controls.borrow_mut().grant(mouse, keyboard);
    }

    pub(super) fn close(mut self, w: &mut Window) {
        self.grant(false, false);
        if let Some(image) = self.image.take() {
            let _ = w.drop_image(image);
        }
    }

    pub(super) fn present(&mut self, frame: Frame, w: &mut Window) {
        let dimensions = frame.pixels.dimensions();
        let mut controls = self.controls.borrow_mut();
        if controls.size != dimensions {
            controls.release();
            controls.size = dimensions;
            controls.bounds = None;
        }
        let image = Arc::new(RenderImage::new([image::Frame::new(frame.pixels)]));
        if let Some(old) = self.image.replace(image) {
            let _ = w.drop_image(old);
        }
    }

    pub(super) fn element(&self) -> Option<impl IntoElement + use<>> {
        let image = self.image.as_ref()?.clone();
        let bounds = self.controls.clone();
        let input = self.controls.clone();
        let grab = self.focus.clone();
        let release = self.controls.clone();
        let outside = self.controls.clone();
        let elsewhere = self.controls.clone();
        let right = self.controls.clone();
        let motion = self.controls.clone();
        let wheel = self.controls.clone();
        let down = self.controls.clone();
        let up = self.controls.clone();
        let mods = self.controls.clone();
        let focus = self.focus.clone();
        Some(
            div()
                .id("remote-video")
                .size_full()
                .relative()
                .track_focus(&self.focus)
                .child(
                    img(ImageSource::Render(image))
                        .size_full()
                        .object_fit(ObjectFit::Contain),
                )
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, _, _| {
                            bounds.borrow_mut().bounds = Some(b);
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .on_mouse_down(MouseButton::Left, move |e, w, cx| {
                    if w.is_window_active() && input.borrow_mut().press(e.position) {
                        w.focus(&grab, cx);
                        cx.stop_propagation();
                    }
                })
                .on_mouse_down(MouseButton::Right, move |e, w, _| {
                    if w.is_window_active() {
                        right.borrow_mut().pointer(e.position, Kind::Secondary, 0);
                    }
                })
                .on_mouse_down_out(move |_, _, _| elsewhere.borrow_mut().release())
                .on_mouse_up(MouseButton::Left, move |e, _, _| {
                    release.borrow_mut().end(e.position)
                })
                .on_mouse_up_out(MouseButton::Left, move |e, _, _| {
                    outside.borrow_mut().end(e.position)
                })
                .on_mouse_move(move |e, w, _| {
                    if w.is_window_active() {
                        motion.borrow_mut().motion(e.position);
                    }
                })
                .on_scroll(move |e, w, _| {
                    if w.is_window_active() {
                        wheel.borrow_mut().wheel(e.position, e.delta);
                    }
                })
                .on_key_down(move |e, w, cx| {
                    if !w.is_window_active() || !down.borrow().typing() {
                        return;
                    }
                    let k = &e.keystroke;
                    let m = k.modifiers;
                    if m.control && m.alt && m.shift && k.key.eq_ignore_ascii_case("x") {
                        down.borrow_mut().release();
                        w.blur(cx);
                    } else if !e.is_held {
                        down.borrow_mut().key(k, true);
                    }
                    w.prevent_default();
                    cx.stop_propagation();
                })
                .on_key_up(move |e, w, cx| {
                    if up.borrow().typing() {
                        up.borrow_mut().key(&e.keystroke, false);
                        w.prevent_default();
                        cx.stop_propagation();
                    }
                })
                .on_modifiers_changed(move |e, w, _| {
                    if w.is_window_active() && focus.is_focused(w) {
                        mods.borrow_mut().modifiers(e.modifiers);
                    }
                })
                .test_support(),
        )
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        self.grant(false, false);
    }
}

#[cfg(test)]
mod tests;
