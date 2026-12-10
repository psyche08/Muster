//! The Flowbar guard (ADR 0429; desk-and-displays §14 item 16, owner
//! decision D2). Flowbar stays installed on Macs where it hosts other
//! services, and its Universal Control runs its own event tap and injector
//! in a helper, `FlowbarInput`, which runs only while Flowbar's desk
//! session is connected. Two taps on one Mac would fight over every key, so
//! musterd refuses to arm keyboard-and-mouse sharing, and stops it, while
//! that helper runs.
//!
//! Only the helper counts: a process named [`INPUT_HELPER`] inside an app
//! bundle whose identifier is [`BUNDLE_ID`]. Flowbar's main app has the same
//! bundle identifier and does not count, so Flowbar may keep running; the
//! refusal says to disconnect Universal Control in Flowbar, never to quit
//! it. The check runs when the owner turns sharing on, at every Resume,
//! when the desk service starts with sharing on, and every
//! [`CHECK_EVERY`] while sharing is on. A stop is sticky: sharing stays off
//! with `stopped_reason` [`STOPPED_REASON`] until the owner turns it on
//! again, which checks again.
//!
//! The processes come from a [`ProcessLister`]. The daemon binary on macOS
//! reads them through libproc; every other daemon, tests included, lists
//! none unless a test injects its own.

use std::path::PathBuf;
#[cfg(target_os = "macos")]
use std::sync::Arc;
use std::sync::Weak;
use std::time::Duration;

use muster_i18n::t;
use tokio_util::sync::CancellationToken;

use crate::{Daemon, Error};

/// The executable name of Flowbar's Universal Control helper.
pub const INPUT_HELPER: &str = "FlowbarInput";
/// Flowbar's bundle identifier (the same as
/// `muster_platform::macos::flowbar::BUNDLE_ID`).
pub const BUNDLE_ID: &str = "local.flowbar.Flowbar";
/// `DeskPolicy.stopped_reason` after the guard stopped sharing.
pub const STOPPED_REASON: &str = "flowbar";
/// How often the guard looks while sharing is on.
pub(crate) const CHECK_EVERY: Duration = Duration::from_secs(2);

/// A running process as the guard sees it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningProcess {
    /// Its executable's path.
    pub executable: PathBuf,
    /// The identifier of the app bundle it runs inside, if any.
    pub bundle_id: Option<String>,
}

/// Lists running processes for the guard.
pub trait ProcessLister: Send + Sync {
    /// The running processes whose executable's file name is `name`. A
    /// lister may return others too; the guard matches each one itself.
    fn named(&self, name: &str) -> Vec<RunningProcess>;
}

/// Lists nothing: every daemon but the macOS daemon binary.
pub(crate) struct NoProcesses;

impl ProcessLister for NoProcesses {
    fn named(&self, _: &str) -> Vec<RunningProcess> {
        Vec::new()
    }
}

/// The running processes through libproc, and each one's bundle identifier
/// through Core Foundation.
#[cfg(target_os = "macos")]
struct Libproc;

#[cfg(target_os = "macos")]
impl ProcessLister for Libproc {
    fn named(&self, name: &str) -> Vec<RunningProcess> {
        use muster_platform::macos::{flowbar, procs};
        procs::executables_named(name)
            .into_iter()
            .map(|executable| {
                let bundle_id =
                    procs::bundle_for_executable(&executable).and_then(flowbar::bundle_identifier);
                RunningProcess {
                    executable,
                    bundle_id,
                }
            })
            .collect()
    }
}

/// The lister the macOS daemon binary uses.
#[cfg(target_os = "macos")]
pub(crate) fn libproc() -> Arc<dyn ProcessLister> {
    Arc::new(Libproc)
}

/// Whether Flowbar's Universal Control helper is among `processes`: an
/// executable named [`INPUT_HELPER`] inside a [`BUNDLE_ID`] bundle. Flowbar's
/// main app, and a helper of that name in any other bundle or none, do not
/// count.
pub(crate) fn universal_control_live(processes: &[RunningProcess]) -> bool {
    processes.iter().any(|process| {
        process
            .executable
            .file_name()
            .is_some_and(|name| name == INPUT_HELPER)
            && process.bundle_id.as_deref() == Some(BUNDLE_ID)
    })
}

/// Whether Flowbar's Universal Control is live on this Mac. The listing
/// runs off the async runtime.
pub(crate) async fn live(daemon: &Daemon) -> bool {
    let lister = daemon.desk.processes();
    tokio::task::spawn_blocking(move || universal_control_live(&lister.named(INPUT_HELPER)))
        .await
        .unwrap_or(false)
}

/// The refusal to arm or resume while Flowbar's Universal Control is live.
pub(crate) async fn refuse_if_live(daemon: &Daemon) -> Result<(), Error> {
    if live(daemon).await {
        log::warn!("desk: Flowbar's Universal Control is connected; sharing not armed");
        return Err(Error::Conflict(t!(desk::DISCONNECT_FLOWBAR).into()));
    }
    Ok(())
}

/// Turns sharing off with [`STOPPED_REASON`]; whether it was on.
pub(crate) fn stop(daemon: &Daemon) -> Result<bool, Error> {
    let edit = daemon.desk.edit();
    let stopped = super::write(daemon, |desk| {
        if !desk.enabled {
            return Ok(false);
        }
        desk.enabled = false;
        desk.stopped_reason = Some(STOPPED_REASON.into());
        Ok(true)
    })?;
    drop(edit);
    if stopped {
        log::warn!("desk: sharing stopped while Flowbar's Universal Control is connected");
        let _ = daemon.changed.send(());
    }
    Ok(stopped)
}

/// The guard while a desk service runs: at once, then every
/// [`CHECK_EVERY`], it stops sharing if sharing is on and Flowbar's
/// Universal Control is live.
pub(crate) async fn guard(daemon: Weak<Daemon>, cancel: CancellationToken) {
    loop {
        let Some(running) = daemon.upgrade() else {
            return;
        };
        let enabled = running.policy().read().unwrap().desk.enabled;
        if enabled && live(&running).await {
            if let Err(error) = stop(&running) {
                log::warn!("desk: sharing not stopped for Flowbar: {error}");
            }
        }
        drop(running);
        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = tokio::time::sleep(CHECK_EVERY) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(executable: &str, bundle_id: Option<&str>) -> RunningProcess {
        RunningProcess {
            executable: executable.into(),
            bundle_id: bundle_id.map(str::to_string),
        }
    }

    /// Only the helper inside Flowbar's bundle counts: not Flowbar's main
    /// app, and not a helper of that name elsewhere.
    #[test]
    fn only_the_input_helper_in_flowbar_counts() {
        let app = process(
            "/Applications/Flowbar.app/Contents/MacOS/Flowbar",
            Some(BUNDLE_ID),
        );
        let elsewhere = process(
            "/Applications/Other.app/Contents/MacOS/FlowbarInput",
            Some("com.example.other"),
        );
        let loose = process("/usr/local/bin/FlowbarInput", None);
        assert!(!universal_control_live(&[app.clone(), elsewhere, loose]));
        let helper = process(
            "/Applications/Flowbar.app/Contents/MacOS/FlowbarInput",
            Some(BUNDLE_ID),
        );
        assert!(universal_control_live(&[app, helper]));
    }
}
