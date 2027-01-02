use super::{Bounds, Pixels, Window};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{cell::Cell, ptr::null_mut};
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};

// The existing Windows viewer renders into a child of this HWND. Keep its
// parent alive across tab changes and GPUI redraws, including during startup.
pub(super) struct Surface {
    child: HWND,
    rect: Cell<Option<[i32; 4]>>,
    visible: Cell<bool>,
}

impl Surface {
    pub(super) fn new(window: &Window) -> Option<Self> {
        let RawWindowHandle::Win32(h) = HasWindowHandle::window_handle(window).ok()?.as_raw()
        else {
            return None;
        };
        let child = unsafe {
            CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                std::ptr::null(),
                WS_CHILD | WS_CLIPSIBLINGS | WS_CLIPCHILDREN,
                0,
                0,
                1,
                1,
                h.hwnd.get() as HWND,
                null_mut(),
                null_mut(),
                std::ptr::null(),
            )
        };
        (!child.is_null()).then_some(Self {
            child,
            rect: Cell::new(None),
            visible: Cell::new(false),
        })
    }
    pub(super) fn id(&self) -> u64 {
        self.child as usize as u64
    }
    pub(super) fn visible(&self, value: bool) {
        self.visible.set(value);
        if !value && self.rect.take().is_some() {
            unsafe {
                ShowWindow(self.child, SW_HIDE);
            }
        }
    }
    pub(super) fn place(&self, w: &Window, b: Bounds<Pixels>) {
        if !self.visible.get() {
            return;
        }
        let pixels = |p: Pixels| (f32::from(p) * w.scale_factor()).round() as i32;
        let rect = [
            pixels(b.origin.x),
            pixels(b.origin.y),
            pixels(b.size.width),
            pixels(b.size.height),
        ];
        if self.rect.get() == Some(rect) {
            return;
        }
        let [x, y, width, height] = rect;
        if unsafe {
            SetWindowPos(
                self.child,
                null_mut(),
                x,
                y,
                width,
                height,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
            )
        } != 0
        {
            self.rect.set(Some(rect));
        }
    }
}
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.child);
        }
    }
}
