//! The Screen Recording permission musterd itself holds: macOS grants it
//! per process, and musterd is the one that captures the screen (remote
//! display, ADR 0017).

unsafe extern "C" {
    fn muster_capture_allowed() -> bool;
    fn muster_capture_request() -> bool;
}

/// Whether musterd may capture the screen.
pub fn allowed() -> bool {
    unsafe { muster_capture_allowed() }
}

/// Asks for Screen Recording; macOS shows its prompt only the first time.
pub fn request() -> bool {
    unsafe { muster_capture_request() }
}
