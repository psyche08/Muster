use super::{Action, Bounds, Connection, Pixels, Window, v1};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{ffi::c_void, ptr::NonNull};

struct Input(Box<dyn Fn(Action)>);
type Callback = unsafe extern "C" fn(*mut c_void, i32, u32, u32, i32);
unsafe extern "C" {
    fn muster_gpui_surface_new(
        video: *mut c_void,
        id: u64,
        context: *mut c_void,
        send: Callback,
    ) -> *mut c_void;
    fn muster_gpui_surface_place(
        view: *mut c_void,
        parent: *mut c_void,
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        mouse: bool,
        keyboard: bool,
    );
    fn muster_gpui_surface_free(view: *mut c_void);
}

unsafe extern "C" fn send(context: *mut c_void, kind: i32, x: u32, y: u32, delta: i32) {
    // Only invoked on the UI thread until surface_free returns.
    let input = unsafe { &*context.cast::<Input>() };
    let action = match kind {
        0..=6 => Action::Pointer(v1::DesktopPointer {
            session: 0,
            kind,
            x,
            y,
            scroll: delta,
        }),
        7 => Action::Keyboard(v1::DesktopKeyboard {
            session: 0,
            input: Some(v1::desktop_keyboard::Input::Stroke(
                v1::desktop_keyboard::Stroke {
                    code: x,
                    down: y != 0,
                    modifiers: delta as u32,
                },
            )),
        }),
        _ => return,
    };
    (input.0)(action)
}

pub(super) struct Surface {
    pub(super) session: u64,
    view: NonNull<c_void>,
    _input: Box<Input>,
}

impl Surface {
    pub(super) fn new(client: &Connection, device: String, session: u64) -> Self {
        let mut input = Box::new(Input(Box::new(
            client.core().desktop_input_sink(device, session),
        )));
        let view = unsafe {
            muster_gpui_surface_new(
                client.decoder(),
                session,
                std::ptr::from_mut(&mut *input).cast(),
                send,
            )
        };
        Self {
            session,
            view: NonNull::new(view).expect("video surface"),
            _input: input,
        }
    }

    pub(super) fn place(&self, w: &Window, b: Bounds<Pixels>, mouse: bool, keyboard: bool) {
        let Ok(handle) = HasWindowHandle::window_handle(w) else {
            return;
        };
        let RawWindowHandle::AppKit(h) = handle.as_raw() else {
            return;
        };
        let points = |p: Pixels| f64::from(f32::from(p));
        unsafe {
            muster_gpui_surface_place(
                self.view.as_ptr(),
                h.ns_view.as_ptr(),
                points(b.origin.x),
                points(b.origin.y),
                points(b.size.width),
                points(b.size.height),
                mouse,
                keyboard,
            )
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        // Release held inputs and remove callbacks before dropping the sender.
        unsafe { muster_gpui_surface_free(self.view.as_ptr()) }
    }
}
