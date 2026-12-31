//! muster-platform (ARCHITECTURE §3.7, §4): the OS-only capabilities musterd
//! needs, each behind a trait so the daemon never links to a platform API
//! directly. macOS is the first target; other systems get honest defaults.
//!
//! The macOS modules compile only on macOS and have not run on this branch's
//! CI host (Linux); they port the rules of the old Swift/Rust adapters and
//! wait for the P0 device checks in docs/P0-validation.md.

pub mod locked_use;
// The monitors helper's protocol (ADR 0017): OS-free, so it is checked on
// every host; the helper and its client are macOS-only.
pub mod monitors_wire;
#[cfg(any(windows, target_os = "macos"))]
pub mod native_chat;
// The desk lanes' interface rules and kernel-event decoder (ADR 0017):
// OS-free, so they are checked on every host; only macOS reads interfaces.
pub mod netif;
// The desk pasteboard helper's protocol and request loop (ADR 0017): OS-free,
// so it is checked on every host; the helper's pasteboard and its client are
// macOS-only.
pub mod pasteboard_wire;
pub mod probe;
// The OS-free part of the session signals (ADR 0017). Only macOS has an
// adapter so far; elsewhere its crate-private parts serve only its tests,
// which run on every host.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub mod session_signals;
pub mod signer;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::secret as windows_secret;
#[cfg(windows)]
pub use windows::terminal as windows_terminal;
#[cfg(windows)]
pub use windows::{code::attach_code, signed_codex_cli};

#[cfg(target_os = "macos")]
pub mod macos;

#[cfg(any(
    windows,
    target_os = "macos",
    all(target_os = "linux", not(target_env = "ohos"))
))]
pub mod engine_socket;

use std::sync::Arc;

#[cfg(windows)]
pub use windows::{desktop_pixels, physical_console_locked, require_ordinary_user};

#[cfg(target_os = "macos")]
pub fn desktop_pixels() -> Option<(u32, u32)> {
    unsafe extern "C" {
        fn CGMainDisplayID() -> u32;
        fn CGDisplayCopyDisplayMode(display: u32) -> *const std::ffi::c_void;
        fn CGDisplayModeGetPixelWidth(mode: *const std::ffi::c_void) -> usize;
        fn CGDisplayModeGetPixelHeight(mode: *const std::ffi::c_void) -> usize;
        fn CGDisplayModeRelease(mode: *const std::ffi::c_void);
    }
    unsafe {
        let mode = CGDisplayCopyDisplayMode(CGMainDisplayID());
        if mode.is_null() {
            return None;
        }
        let size = (
            CGDisplayModeGetPixelWidth(mode) as u32,
            CGDisplayModeGetPixelHeight(mode) as u32,
        );
        CGDisplayModeRelease(mode);
        Some(size)
    }
}

/// What only the operating system knows about the console session.
pub trait Platform: Send + Sync {
    fn locked_use(&self, _dir: &std::path::Path) -> Option<Arc<dyn locked_use::LockedUseOs>> {
        None
    }
    /// The AX agent's reads and writes in other apps (ADR 0024); `None`
    /// where the platform has none.
    fn ax_agent(&self) -> Option<Arc<dyn muster_agent::ax_agent::Os>> {
        None
    }
    /// The same through `backend`, where this platform has it.
    fn ax_backend(
        &self,
        backend: muster_agent::ax_agent::Backend,
    ) -> Option<Arc<dyn muster_agent::ax_agent::Os>> {
        match backend {
            muster_agent::ax_agent::Backend::Native => self.ax_agent(),
            muster_agent::ax_agent::Backend::Cua => None,
        }
    }
    /// The console session is locked (screen lock / login window).
    fn locked(&self) -> bool {
        false
    }
    /// The daemon runs in the console user's session.
    fn on_console(&self) -> bool {
        true
    }
    /// Whether the OS lets this process drive other apps' controls
    /// (macOS Accessibility); `None` where no such permission exists.
    fn accessibility(&self) -> Option<bool> {
        None
    }
    /// Asks the OS for that permission (a prompt on macOS); returns the
    /// state afterwards.
    fn request_accessibility(&self) -> Option<bool> {
        self.accessibility()
    }
    /// Whether `pid`, still the launch that began at `start`, is the child of
    /// a registered desktop application and both satisfy `requirement` (a
    /// code signing requirement): the app's own helper, not a standalone
    /// launch of its binary. `false` where this cannot be known.
    fn signed_app_child(&self, _pid: u32, _start: u64, _requirement: &str) -> bool {
        false
    }
    /// A diagnostic for the desktop's own user (`muster debug <what> [arg]`):
    /// macOS knows `ax-dump <pid|Claude>`, `ax-windows <pid|App> [x,y]` and
    /// `ax-sessions <pid|Claude>`; Windows knows `ax-chat [Claude|ChatGPT]`
    /// and `ax-code [Codex|Claude]`, a count-only report of what the
    /// adapter for that app's sessions sees.
    fn debug(&self, what: &str, _arg: &str) -> Result<String, String> {
        Err(format!("no diagnostic {what:?} on this platform"))
    }
}

/// Right for a Linux server and for phones (no console to lock).
pub struct DefaultPlatform;

impl Platform for DefaultPlatform {}

/// The platform for this build: lock state and console presence.
pub fn platform() -> Arc<dyn Platform> {
    #[cfg(target_os = "macos")]
    {
        Arc::new(macos::lock::MacPlatform)
    }
    #[cfg(windows)]
    {
        Arc::new(windows::Windows)
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        Arc::new(DefaultPlatform)
    }
}

/// Requirement strings the controllers check before touching a process.
/// The desktop apps' own come from `muster_core::apps::DesktopApp::requirement`.
pub mod requirements {
    /// Claude Code CLI, whose runtime files name the sessions it runs.
    pub const CLAUDE_CLI: &str = "identifier \"com.anthropic.claude-code\" and anchor apple generic and certificate leaf[subject.OU] = \"Q6L2SF6YDW\"";
}
