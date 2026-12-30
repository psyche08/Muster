use super::Window;
use std::ffi::{CString, c_char, c_void};
use std::ptr::NonNull;

unsafe extern "C" {
    fn mg_owner_begin(reason: *const c_char) -> *mut c_void;
    fn mg_owner_poll(check: *mut c_void) -> i32;
    fn mg_owner_end(check: *mut c_void);
}

pub(super) struct Prompt(NonNull<c_void>);

impl Prompt {
    pub(super) fn new(_: &Window, reason: &str) -> Option<Self> {
        let reason = CString::new(reason).ok()?;
        // SAFETY: the adapter copies the reason before returning a retained object.
        NonNull::new(unsafe { mg_owner_begin(reason.as_ptr()) }).map(Self)
    }

    pub(super) fn poll(&self) -> Option<bool> {
        // SAFETY: the handle is retained until Drop and read atomically.
        match unsafe { mg_owner_poll(self.0.as_ptr()) } {
            0 => None,
            1 => Some(true),
            _ => Some(false),
        }
    }
}

impl Drop for Prompt {
    fn drop(&mut self) {
        // SAFETY: sole owner, balanced with the retain in mg_owner_begin.
        unsafe { mg_owner_end(self.0.as_ptr()) }
    }
}
