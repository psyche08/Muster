use super::{Signing, Window};
use std::{
    ffi::{CString, c_char, c_void},
    ptr::NonNull,
};

unsafe extern "C" {
    fn mg_presence_provisioned() -> i32;
    fn mg_presence_start(
        reason: *const c_char,
        message: *const u8,
        len: usize,
        key: *const u8,
    ) -> *mut c_void;
    fn mg_presence_read(object: *mut c_void, bytes: *mut u8, len: usize) -> isize;
    fn mg_presence_cancel(object: *mut c_void);
}

pub(super) fn supported() -> bool {
    // SAFETY: only checks the app's code identity and platform support.
    unsafe { mg_presence_provisioned() == 1 }
}

pub(super) struct Prompt(NonNull<c_void>);
impl Prompt {
    pub(super) fn start(_: &Window, request: Option<&Signing>) -> Option<Self> {
        let (reason, bytes, key) = match request {
            Some(signing) => {
                let auth = signing.challenge();
                (
                    auth.reason.as_str(),
                    auth.message.as_slice(),
                    signing.public_key().as_ptr(),
                )
            }
            None => ("", &[][..], std::ptr::null()),
        };
        let reason = CString::new(reason).ok()?;
        // SAFETY: Swift copies all inputs before returning a retained prompt.
        NonNull::new(unsafe {
            mg_presence_start(reason.as_ptr(), bytes.as_ptr(), bytes.len(), key)
        })
        .map(Self)
    }
    pub(super) fn poll(&mut self) -> Option<Result<Vec<u8>, ()>> {
        let mut bytes = [0; 80];
        // SAFETY: the prompt is retained until drop. The callee bounds
        // writes to the supplied capacity and never retains the output.
        match unsafe { mg_presence_read(self.0.as_ptr(), bytes.as_mut_ptr(), bytes.len()) } {
            0 => None,
            n @ 1..=80 => Some(Ok(bytes[..n as usize].to_vec())),
            _ => Some(Err(())),
        }
    }
}
impl Drop for Prompt {
    fn drop(&mut self) {
        // SAFETY: balance the single retain, cancelling the OS context.
        unsafe { mg_presence_cancel(self.0.as_ptr()) }
    }
}
