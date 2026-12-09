//! The monitors helper as the monitors actor sees it (ADR 0432): something
//! that lists displays, reads and writes levels, answers pings from its main
//! thread, and can be stopped or killed. On macOS it is `muster-panel
//! --monitors` through `muster_platform::macos::monitors_client`; tests use a
//! fake that can stop answering.
//!
//! [`watch`] is the supervision ping (desk-and-displays §7.2): an echo from
//! the helper's main thread every [`PING_INTERVAL`], with a
//! [`PING_DEADLINE`] (2 s), or [`CONFIGURATION_PING_DEADLINE`] (10 s) while a
//! display configuration request holds that thread. A missed echo kills the
//! helper with SIGKILL; the actor then takes the crash path.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use muster_monitors::control::Method;
use muster_platform::monitors_wire::{
    Body, CONFIGURATION_PING_DEADLINE, CallError, Configuration, DdcRecord, Display, PING_DEADLINE,
    PING_INTERVAL, Read, Value,
};
use tokio::sync::mpsc;

/// What the helper reports on its own, in order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Notice {
    /// The reconfiguration callback fired with these
    /// `CGDisplayChangeSummaryFlags`.
    Reconfigured { flags: u32 },
    /// One DDC/I2C transaction (already in musterd's log).
    Ddc(DdcRecord),
    /// The helper is stopping in order.
    Stopped,
    /// The helper's pipe closed: it exited or was killed. Every call still
    /// waiting has ended with [`CallError::Gone`].
    Exited,
}

/// A running helper.
#[async_trait]
pub(crate) trait Helper: Send + Sync {
    /// Echoed by the helper's main thread.
    async fn ping(&self) -> Result<Duration, CallError>;
    /// Every online display, DisplayServices levels read again; no DDC.
    async fn list(&self) -> Result<Vec<Display>, CallError>;
    /// One display's level by `method`.
    async fn read(&self, uuid: &str, method: Method) -> Result<Read, CallError>;
    /// Sets `value`, read back when `verify`.
    async fn set(&self, uuid: &str, value: Value, verify: bool) -> Result<Body, CallError>;
    /// Whether the helper found the display configuration call.
    fn configuration(&self) -> bool;
    /// Disconnects or reconnects a display (ADR 0434). Holds the helper's
    /// main thread for up to [`CONFIGURATION_PING_DEADLINE`].
    async fn configure(&self, configuration: Configuration) -> Result<Body, CallError>;
    /// Closes its stdin and kills it if it has not exited after
    /// `STOP_GRACE` (300 ms). Returns once it has exited.
    async fn stop(&self);
    /// SIGKILL now. Returns once it has exited.
    async fn kill(&self);
}

/// A started helper and its notices, which end with [`Notice::Exited`].
pub(crate) type Started = (Arc<dyn Helper>, mpsc::UnboundedReceiver<Notice>);

/// Starts helpers.
#[async_trait]
pub(crate) trait Launcher: Send + Sync {
    async fn launch(&self) -> Result<Started, String>;
}

/// The ping deadline now: longer while a display configuration request
/// runs on the helper's main thread (desk-and-displays §7.2).
pub(crate) fn ping_deadline(configuring: bool) -> Duration {
    if configuring {
        CONFIGURATION_PING_DEADLINE
    } else {
        PING_DEADLINE
    }
}

/// How the supervision ping ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Watched {
    /// The helper went away by itself.
    Gone,
    /// An echo missed its deadline and the helper was killed.
    Hung,
}

/// Pings `helper`'s main thread every [`PING_INTERVAL`] until it is gone.
/// An echo that misses [`ping_deadline`] kills the helper, counted from the
/// last echo while `configuring` holds, so a client that gives up on a
/// single ping sooner does not cut a configuration short. `configuring` is
/// read again when an echo is missed, so a ping sent just before a
/// configuration began gets the longer deadline too.
pub(crate) async fn watch(helper: Arc<dyn Helper>, configuring: Arc<AtomicBool>) -> Watched {
    let mut last_echo = tokio::time::Instant::now();
    loop {
        tokio::time::sleep(PING_INTERVAL).await;
        let deadline = ping_deadline(configuring.load(Ordering::Acquire));
        match tokio::time::timeout(deadline, helper.ping()).await {
            Ok(Ok(_)) => last_echo = tokio::time::Instant::now(),
            Ok(Err(CallError::Gone)) => return Watched::Gone,
            _ if last_echo.elapsed() < ping_deadline(configuring.load(Ordering::Acquire)) => {}
            Ok(Err(_)) | Err(_) => {
                helper.kill().await;
                return Watched::Hung;
            }
        }
    }
}

/// `muster-panel --monitors`, the bundle's helper.
#[cfg(target_os = "macos")]
pub(crate) struct PanelLauncher;

#[cfg(target_os = "macos")]
#[async_trait]
impl Launcher for PanelLauncher {
    async fn launch(&self) -> Result<Started, String> {
        use muster_platform::macos::monitors_client::{MonitorsClient, Notice as ClientNotice};
        let path = muster_platform::macos::bundle::panel()?;
        let (client, mut notices) = MonitorsClient::spawn(&path)
            .await
            .map_err(|error| error.to_string())?;
        let ready = client.ready();
        log::info!(
            "monitors helper ready: pid {}, watching {}, DisplayServices {}, DDC {}, display configuration {}",
            ready.pid,
            ready.watching,
            ready.display_services,
            ready.ddc,
            ready.configuration
        );
        let (sender, receiver) = mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(notice) = notices.recv().await {
                let notice = match notice {
                    ClientNotice::Reconfigured { flags, .. } => Notice::Reconfigured { flags },
                    ClientNotice::Ddc(record) => Notice::Ddc(record),
                    ClientNotice::Stopped { .. } => Notice::Stopped,
                    ClientNotice::Exited => Notice::Exited,
                };
                if sender.send(notice).is_err() {
                    break;
                }
            }
        });
        Ok((Arc::new(Client(client)), receiver))
    }
}

#[cfg(target_os = "macos")]
struct Client(muster_platform::macos::monitors_client::MonitorsClient);

#[cfg(target_os = "macos")]
#[async_trait]
impl Helper for Client {
    async fn ping(&self) -> Result<Duration, CallError> {
        self.0.ping().await
    }
    async fn list(&self) -> Result<Vec<Display>, CallError> {
        self.0.list().await
    }
    async fn read(&self, uuid: &str, method: Method) -> Result<Read, CallError> {
        self.0.read(uuid, method).await
    }
    async fn set(&self, uuid: &str, value: Value, verify: bool) -> Result<Body, CallError> {
        self.0.set(uuid, value, verify).await
    }
    fn configuration(&self) -> bool {
        self.0.ready().configuration
    }
    async fn configure(&self, configuration: Configuration) -> Result<Body, CallError> {
        self.0.configure(&configuration).await
    }
    async fn stop(&self) {
        self.0.stop().await;
    }
    async fn kill(&self) {
        self.0.kill().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configuration_gets_the_longer_deadline() {
        assert_eq!(ping_deadline(false), Duration::from_secs(2));
        assert_eq!(ping_deadline(true), Duration::from_secs(10));
        assert_eq!(PING_INTERVAL, Duration::from_secs(1));
    }
}
