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
//! it. The check runs when the owner turns sharing on, at every Resume and
//! at every arm of this Mac's capture. The guard runs it while sharing is
//! on, but only where Flowbar is installed (ADR 0450: sharing is on by
//! default, and most Macs never have Flowbar). When the desk service starts
//! with sharing on, the guard looks up whether Flowbar is installed; only
//! if it is does it check at once, and then every [`CHECK_EVERY`]. It
//! looks the install up again every [`INSTALLED_EVERY`]. A hold an arm
//! found ([`hold`]) it checks every [`CHECK_EVERY`] whatever the lookup
//! said, until the helper ends.
//!
//! What a live helper does depends on the owner's choice (ADR 0450). Sharing
//! the owner turned on stops, and the stop is sticky: sharing stays off with
//! `stopped_reason` [`STOPPED_REASON`] until the owner turns it on again,
//! which checks again. Sharing on by default, which the owner never chose,
//! is held off instead ([`hold`]): nothing is written, the status reads off
//! with the same reason, and sharing is on again once the helper ends.
//!
//! The processes come from a [`ProcessLister`]. The daemon binary on macOS
//! reads them through libproc; every other daemon, tests included, lists
//! none unless a test injects its own.

use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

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
/// How often the guard looks up whether Flowbar is installed.
pub(crate) const INSTALLED_EVERY: Duration = Duration::from_secs(60);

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

    /// Whether an app whose bundle identifier is `bundle_id` is installed.
    /// The guard lists processes every [`CHECK_EVERY`] only while Flowbar
    /// is (ADR 0450); every arm lists them whatever this answers. A lister
    /// that cannot tell answers yes.
    fn installed(&self, bundle_id: &str) -> bool {
        let _ = bundle_id;
        true
    }
}

/// Lists nothing: every daemon but the macOS daemon binary.
pub(crate) struct NoProcesses;

impl ProcessLister for NoProcesses {
    fn named(&self, _: &str) -> Vec<RunningProcess> {
        Vec::new()
    }

    fn installed(&self, _: &str) -> bool {
        false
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

    /// Through Launch Services, which launches nothing and asks no
    /// permission; an answer it cannot give counts as installed.
    fn installed(&self, bundle_id: &str) -> bool {
        muster_platform::macos::automation::installed(bundle_id) != Some(false)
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

/// Stops sharing the owner turned on with [`STOPPED_REASON`], a sticky
/// stop; whether it was on. Sharing on by default is held instead
/// ([`hold`]), and sharing that is off stays as it is.
pub(crate) fn stop(daemon: &Daemon) -> Result<bool, Error> {
    let edit = daemon.desk.edit();
    let stopped = super::write(daemon, |desk| {
        Ok(desk.sharing == Some(true) && desk.stop(STOPPED_REASON))
    })?;
    drop(edit);
    if stopped {
        log::warn!("desk: sharing stopped while Flowbar's Universal Control is connected");
        let _ = daemon.changed.send(());
    }
    Ok(stopped)
}

/// Holds sharing that is on by default off while Flowbar's Universal
/// Control is `live`, and lets it go once not (ADR 0450). Nothing is
/// written: the hold is never the owner's, and it ends with the helper or
/// with the owner's first choice.
pub(crate) fn hold(daemon: &Daemon, live: bool) {
    let held = live && {
        let desk = &daemon.policy().read().unwrap().desk;
        desk.sharing.is_none() && desk.enabled()
    };
    if !daemon.desk.set_held(held) {
        return;
    }
    if held {
        log::warn!("desk: sharing is off while Flowbar's Universal Control is connected");
    } else {
        log::info!("desk: Flowbar's Universal Control no longer holds sharing off");
    }
    daemon.desk.changed();
    let _ = daemon.changed.send(());
}

/// Flowbar's Universal Control is `live`, or no longer: the hold of a
/// default follows it, and sharing the owner turned on stops.
pub(crate) fn found(daemon: &Daemon, live: bool) {
    hold(daemon, live);
    if live {
        if let Err(error) = stop(daemon) {
            log::warn!("desk: sharing not stopped for Flowbar: {error}");
        }
    }
}

/// Whether `lister` finds Flowbar installed, looked up off the async
/// runtime.
async fn installed(lister: Arc<dyn ProcessLister>) -> bool {
    tokio::task::spawn_blocking(move || lister.installed(BUNDLE_ID))
        .await
        .unwrap_or(true)
}

/// The guard while a desk service runs. While sharing is on and Flowbar is
/// installed (looked up every [`INSTALLED_EVERY`], and again whenever the
/// lister changes), it looks at once and then every [`CHECK_EVERY`]: it
/// stops sharing the owner turned on, or holds a default off, while
/// Flowbar's Universal Control is live, and lets a hold go once it is not.
/// It also watches a hold an arm found where Flowbar read as not installed.
pub(crate) async fn guard(daemon: Weak<Daemon>, cancel: CancellationToken) {
    // The last lookup: when, its answer, and the lister that gave it.
    let mut looked_up: Option<(Instant, bool, Arc<dyn ProcessLister>)> = None;
    loop {
        let Some(running) = daemon.upgrade() else {
            return;
        };
        let enabled = running.policy().read().unwrap().desk.enabled();
        // Read before this round looks. A hold set after this read came
        // from an arm whose look is newer than this round's, so this round
        // must not undo it.
        let was_held = running.desk.held();
        let lister = running.desk.processes();
        let cached = looked_up
            .as_ref()
            .filter(|(at, _, asked)| at.elapsed() < INSTALLED_EVERY && Arc::ptr_eq(asked, &lister))
            .map(|(_, present, _)| *present);
        let present = if !enabled {
            false
        } else if was_held {
            // A hold an arm found is watched until the helper ends, even
            // where Flowbar read as not installed.
            true
        } else if let Some(present) = cached {
            present
        } else {
            let present = installed(lister.clone()).await;
            looked_up = Some((Instant::now(), present, lister));
            present
        };
        let connected = present && live(&running).await;
        if cancel.is_cancelled() {
            return;
        }
        // With sharing off nothing is held. Otherwise only this round's own
        // look counts: a live helper holds or stops, and a helper gone
        // ends only a hold that was there before this round looked.
        if !enabled || connected || (present && was_held) {
            found(&running, connected);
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
