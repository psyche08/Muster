//! Workspace and AX callbacks only report a process to recheck. The bridge
//! still validates the executable, launch, signature and session on use.
use std::ffi::{CStr, c_char, c_void};
use std::ptr::NonNull;
use std::sync::{Once, OnceLock};
use tokio::sync::broadcast;

use super::codesign::process_start;
use muster_agent::profile::APPS;

unsafe extern "C" {
    fn muster_discovery_start(wake: extern "C" fn(i32, *const c_char));
    fn muster_discovery_observe(pid: i32) -> *mut c_void;
    fn muster_discovery_remove(observer: *mut c_void);
}

static EVENTS: OnceLock<broadcast::Sender<u32>> = OnceLock::new();

extern "C" fn changed(pid: i32, path: *const c_char) {
    if pid <= 0 {
        return;
    }
    if !path.is_null() {
        // SAFETY: Workspace supplies a NUL-terminated path for this call.
        let path = unsafe { CStr::from_ptr(path) }.to_bytes();
        if !path.is_empty()
            && !APPS
                .into_iter()
                .any(|p| p.driven() && p.gui.is_some() && path.ends_with(p.executable.as_bytes()))
        {
            return;
        }
    }
    if let Some(events) = EVENTS.get() {
        let _ = events.send(pid as u32);
    }
}

/// Subscribe before the startup inventory. Lag explicitly requests a rescan.
pub fn subscribe() -> broadcast::Receiver<u32> {
    let receiver = EVENTS.get_or_init(|| broadcast::channel(64).0).subscribe();
    install_workspace();
    receiver
}

fn install_workspace() {
    static INSTALL: Once = Once::new();
    // SAFETY: the callback is process-static and holds no daemon pointer.
    INSTALL.call_once(|| unsafe { muster_discovery_start(changed) });
}

pub struct Observer {
    raw: NonNull<c_void>,
    start: u64,
}

// SAFETY: a single owner removes the Core Foundation source and releases
// its +1 reference. Only the main run loop runs its context-free callback.
unsafe impl Send for Observer {}

impl Observer {
    pub fn install(pid: u32) -> Option<Self> {
        install_workspace();
        let start = process_start(pid)?;
        // SAFETY: returns a retained observer or null. Drop balances the retain.
        let raw = NonNull::new(unsafe { muster_discovery_observe(pid.try_into().ok()?) })?;
        let observer = Self { raw, start };
        observer.current(pid).then_some(observer)
    }

    pub fn current(&self, pid: u32) -> bool {
        process_start(pid) == Some(self.start)
    }
}

impl Drop for Observer {
    fn drop(&mut self) {
        // SAFETY: this is the unique reference returned by the shim.
        unsafe { muster_discovery_remove(self.raw.as_ptr()) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filters_unrelated_apps_and_preserves_pid_only_notifications() {
        let mut rx = EVENTS.get_or_init(|| broadcast::channel(64).0).subscribe();
        changed(-1, std::ptr::null());
        changed(
            123,
            c"/Applications/Sample.app/Contents/MacOS/Sample".as_ptr(),
        );
        assert!(rx.try_recv().is_err());
        changed(
            234,
            c"/Applications/ChatGPT.app/Contents/MacOS/ChatGPT".as_ptr(),
        );
        changed(345, std::ptr::null());
        assert_eq!(rx.try_recv().unwrap(), 234);
        assert_eq!(rx.try_recv().unwrap(), 345);
    }
}
