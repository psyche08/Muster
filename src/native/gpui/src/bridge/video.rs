use std::{ffi::c_void, ptr::NonNull};
unsafe extern "C" {
    fn muster_gpui_video_new() -> *mut c_void;
    fn muster_gpui_video_submit(video: *mut c_void, id: u64, data: *const u8, len: usize);
    fn muster_gpui_video_free(video: *mut c_void);
}

pub(super) struct Decoder(NonNull<c_void>);
// SAFETY: The retained Swift decoder serializes submission with a lock.
// Only the main thread observes its published surface. ARC release is thread safe.
unsafe impl Send for Decoder {}
unsafe impl Sync for Decoder {}

impl Default for Decoder {
    fn default() -> Self {
        Self(NonNull::new(unsafe { muster_gpui_video_new() }).expect("video decoder"))
    }
}
impl Decoder {
    pub(super) fn ptr(&self) -> *mut c_void {
        self.0.as_ptr()
    }

    pub(super) fn submit(&self, session: u64, bytes: &[u8]) {
        // Swift copies the bytes before returning.
        unsafe { muster_gpui_video_submit(self.ptr(), session, bytes.as_ptr(), bytes.len()) }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        unsafe { muster_gpui_video_free(self.ptr()) }
    }
}
