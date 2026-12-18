//! The phone sets a durable preference. Only the panel process can report
//! that the Mac has acquired its assertions and covered the current screens.
use crate::Error;
use muster_agent::display;
use muster_agent::display_text::{Text, k, names};
use muster_proto::v1::DisplayBlackout;
use muster_store::Store;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

const KEY: &str = "display.blackout";
/// `status` while the mask is off: released phone apps compare it, so it
/// keeps this text rather than the English one (archived ADR 0412 slice 3).
const OFF_STATUS: &str = "已关闭"; // i18n: protocol (compared by released clients)
pub(crate) struct Blackout {
    // Serialize persistence with publishing the corresponding desired state.
    desired: Mutex<watch::Sender<bool>>,
    observed: Arc<Mutex<Option<Text>>>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl Blackout {
    /// `monitors`, when this Mac controls display brightness, stops its
    /// helper before the panel covers the screens (ADR 0017).
    #[cfg(target_os = "macos")]
    pub fn start(
        store: &Store,
        monitors: Option<crate::monitors::Monitors>,
    ) -> Result<Self, Error> {
        Self::with_panel(store, muster_platform::macos::bundle::panel, monitors)
    }

    #[cfg(target_os = "macos")]
    fn with_panel(
        store: &Store,
        path: impl Fn() -> Result<std::path::PathBuf, String> + Send + 'static,
        monitors: Option<crate::monitors::Monitors>,
    ) -> Result<Self, Error> {
        let (desired, rx) = watch::channel(store.kv_get(KEY)?.as_deref() == Some(b"on"));
        let observed = Arc::new(Mutex::new(None));
        let task = tokio::spawn(supervise(rx, observed.clone(), path, monitors));
        Ok(Self {
            desired: Mutex::new(desired),
            observed,
            task: Mutex::new(Some(task)),
        })
    }

    pub fn set(&self, store: &Store, on: bool, locked: bool) -> Result<(), Error> {
        let desired = self.desired.lock().unwrap();
        if *desired.borrow() == on {
            return Ok(());
        }
        if on && locked {
            return Err(Error::Conflict(muster_agent::display!(
                daemon_errors::UNLOCK_MAC_BEFORE_TURNING_FORCED_MASK
            )));
        }
        store.kv_set(KEY, if on { b"on" } else { b"off" })?;
        desired.send_replace(on);
        Ok(())
    }

    /// Whether the owner asked for the blackout, whatever the panel reports.
    pub fn enabled(&self) -> bool {
        *self.desired.lock().unwrap().borrow()
    }

    /// A blackout the owner turned `on` or off, with no panel to supervise.
    #[cfg(test)]
    pub(crate) fn fixed(on: bool) -> Self {
        Self {
            desired: Mutex::new(watch::channel(on).0),
            observed: Default::default(),
            task: Mutex::new(None),
        }
    }

    pub fn view(&self) -> DisplayBlackout {
        let enabled = *self.desired.lock().unwrap().borrow();
        let observation = self.observed.lock().unwrap();
        let keyed = match (enabled, observation.as_ref()) {
            (true, None) => display!(device_blackout::TURNING_ON),
            (true, Some(report)) => report.clone(),
            (false, Some(_)) => display!(device_blackout::TURNING_OFF),
            (false, None) => display!(device_blackout::MAC_OFF),
        };
        let (mut status, status_text) = keyed.split();
        if names(status_text.as_ref(), k::device_blackout::MAC_OFF) {
            status = OFF_STATUS.into();
        }
        DisplayBlackout {
            enabled,
            status,
            status_text,
        }
    }

    pub async fn stop(&self) {
        let task = self.task.lock().unwrap().take();
        if let Some(task) = task {
            task.abort();
            let _ = task.await;
        }
    }
}

#[cfg(target_os = "macos")]
async fn supervise(
    mut desired: watch::Receiver<bool>,
    observed: Arc<Mutex<Option<Text>>>,
    path: impl Fn() -> Result<std::path::PathBuf, String>,
    monitors: Option<crate::monitors::Monitors>,
) {
    use std::time::Duration;
    // Held from before the panel starts until the owner turns the blackout
    // off, across the panel's retries: the monitors helper stays stopped
    // (desk-and-displays §7.4).
    let mut hold = None;
    loop {
        if desired.has_changed().is_err() || desired.wait_for(|on| *on).await.is_err() {
            return;
        }
        if hold.is_none() {
            if let Some(monitors) = &monitors {
                hold = Some(monitors.raise(crate::monitors::Cover::Blackout).await);
            }
        }
        let result = run_panel(&mut desired, &observed, path()).await;
        match result {
            Ok(()) => *observed.lock().unwrap() = None,
            Err(error) => {
                *observed.lock().unwrap() =
                    Some(display!(device_blackout::MAC_RETRYING, error = error));
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(3)) => {}
                    changed = desired.changed() => if changed.is_err() { return; }
                }
                *observed.lock().unwrap() = None;
            }
        }
        if !*desired.borrow() {
            hold = None;
        }
    }
}

#[cfg(target_os = "macos")]
async fn run_panel(
    desired: &mut watch::Receiver<bool>,
    observed: &Mutex<Option<Text>>,
    path: Result<std::path::PathBuf, String>,
) -> anyhow::Result<()> {
    use muster_platform::macos::blackout::FLAG;
    use std::{process::Stdio, time::Duration};
    use tokio::io::AsyncReadExt;
    let path = path.map_err(anyhow::Error::msg)?;
    let mut child = tokio::process::Command::new(path)
        .arg(FLAG)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut reports = child.stdout.take().expect("piped stdout");
    let mut first = true;
    loop {
        tokio::select! {
            _ = async { drop(desired.wait_for(|on| !*on).await); } => {
                drop(child.stdin.take());
                if tokio::time::timeout(Duration::from_secs(2), child.wait()).await.is_err() {
                    child.kill().await?;
                }
                return Ok(());
            }
            report = reports.read_u8() => {
                *observed.lock().unwrap() = Some(match report? {
                    b'1' => display!(device_blackout::MAC_COVERED),
                    b'0' => display!(device_blackout::MAC_WAITING),
                    _ => anyhow::bail!("invalid panel status"),
                });
                first = false;
            }
            _ = tokio::time::sleep(Duration::from_secs(5)), if first => {
                anyhow::bail!("display helper did not report readiness");
            }
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt, time::Duration};

    async fn await_status(mode: &Blackout, expected: muster_agent::display_text::Key) {
        tokio::time::timeout(Duration::from_secs(5), async {
            while !names(mode.view().status_text.as_ref(), expected) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("expected {}, got {:?}", expected.name(), mode.view()));
    }

    #[tokio::test]
    async fn blackout_recovers_persisted_intent_and_releases_the_panel() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("blackout.db")).unwrap();
        // A fake helper reports the same readiness byte and waits for EOF.
        // No AppKit or power changes run on the test machine.
        let helper = dir.path().join("panel");
        fs::write(&helper, "#!/bin/sh\nprintf 1\nexec /bin/cat\n").unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).unwrap();
        let start = || {
            let path = helper.clone();
            Blackout::with_panel(&store, move || Ok(path.clone()), None).unwrap()
        };
        let first = start();
        assert!(first.set(&store, true, true).is_err());
        assert!(!first.view().enabled);
        first.set(&store, true, false).unwrap();
        first.set(&store, true, true).unwrap();
        await_status(&first, k::device_blackout::MAC_COVERED).await;
        first.stop().await;

        let restarted = start();
        assert!(restarted.view().enabled);
        await_status(&restarted, k::device_blackout::MAC_COVERED).await;
        restarted.set(&store, false, true).unwrap();
        await_status(&restarted, k::device_blackout::MAC_OFF).await;
        assert_eq!(restarted.view().status, OFF_STATUS);
        assert_eq!(store.kv_get(KEY).unwrap().unwrap(), b"off");
        restarted.stop().await;
    }
}
