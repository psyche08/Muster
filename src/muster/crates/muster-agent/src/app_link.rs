//! An app's own local interface: a socket the app, or Muster's plugin
//! inside it, serves on this machine (`Route::Plugin`). The app's driver
//! supplies the link; the daemon reads every link on the link's own period
//! and answers, as the [`Host`], who the process serving it is. Nothing
//! here knows an app: a link's protocol and its controllers belong to the
//! module that owns the app.

use std::any::Any;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::AgentService;
use crate::controller::ProcessIdentity;

/// Who the process serving an app's local interface is. musterd answers
/// with the platform's code signature and launch-time checks.
pub trait Host: Send + Sync {
    /// The launch identity of `pid` when it is genuinely the app.
    fn verify(&self, pid: u32) -> Option<ProcessIdentity>;
    /// Whether `process` has exited (its pid is gone or was reused).
    fn exited(&self, process: ProcessIdentity) -> bool;
    /// Whether `path` is a file only the current user can read and write
    /// (owned by them, mode 0600). A host that cannot tell answers no.
    fn private_file(&self, _path: &Path) -> bool {
        false
    }
    /// The process at the other end of a connected Unix socket. A host
    /// that cannot tell answers `None`, and the link is not driven.
    #[cfg(unix)]
    fn socket_peer(&self, _socket: &std::os::unix::net::UnixStream) -> Option<u32> {
        None
    }
    /// Starts the app in the background and hidden, with `args` for the new
    /// launch, when no process of it runs: the person's frontmost app keeps
    /// the foreground. Whether a launch was asked for. A host that cannot
    /// start the app answers no.
    fn start_hidden(&self, _args: &[&str]) -> bool {
        false
    }
}

/// One app's live link, as its driver built it from the configuration.
pub trait AppLink: Send + Sync {
    /// How often the daemon reads the link.
    fn period(&self) -> Duration;
    /// Reads the app once and brings the service up to date: controllers
    /// bound to the launch that serves the link, their state, and their
    /// detachment when that launch exits or another replaces it. Blocking;
    /// the daemon runs it off its runtime.
    fn refresh(self: Arc<Self>, agent: &AgentService, host: &dyn Host);
    /// The link as its own type, for the module that owns the app.
    fn as_any(self: Arc<Self>) -> Arc<dyn Any + Send + Sync>;
}
