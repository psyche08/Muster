//! A local streaming RPC is the lifetime of the local user's explicit choice.
#[cfg(any(
    windows,
    target_os = "linux",
    target_env = "ohos",
    target_vendor = "apple",
    test
))]
pub(super) mod confirmation;
#[cfg(any(windows, target_os = "macos", test))]
pub(super) mod occupancy;
pub(super) mod permissions;
use crate::{Daemon, Error};
#[cfg(any(windows, target_os = "macos"))]
pub(crate) const FIXED_KEYBOARD_SERVICE: &str = "desktop.fixed-keyboard.v1";
use muster_core::DeviceId;
use muster_proto::v1::{self, desktop_session_request::Action};
use muster_rpc::EventSink;
use std::sync::Arc;
#[cfg(windows)]
pub(crate) mod console_worker;
#[cfg(any(
    windows,
    target_os = "linux",
    target_env = "ohos",
    target_vendor = "apple"
))]
mod engine;
#[cfg(any(windows, target_os = "macos"))]
pub(super) mod host;
#[cfg(any(target_os = "macos", test))]
mod idle;
#[cfg(windows)]
mod viewer;

pub(super) async fn run(
    daemon: &Arc<Daemon>,
    request: v1::DesktopSessionRequest,
    events: EventSink,
) -> Result<(), Error> {
    let peer = DeviceId::from_hex(&request.device).map_err(|_| {
        Error::Invalid(muster_agent::display!(
            daemon_errors::INVALID_DESKTOP_DEVICE
        ))
    })?;
    let action = request.action.ok_or_else(|| {
        Error::Invalid(muster_agent::display!(
            daemon_errors::MISSING_DESKTOP_ACTION
        ))
    })?;
    if matches!(
        action,
        Action::RememberAccess(_) | Action::ShareView(_) | Action::ShareMouse(_)
    ) {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::MANAGE_INCOMING_DESKTOP_ACCESS_SETTINGS
        )));
    }
    #[cfg(any(
        windows,
        target_os = "linux",
        target_env = "ohos",
        target_vendor = "apple"
    ))]
    if let Action::ConfirmTakeover(id) = action {
        return daemon.desktop_confirmation.confirm(peer, id);
    }
    #[cfg(any(target_vendor = "apple", target_env = "ohos", target_os = "linux"))]
    if let Action::Pointer(p) = action {
        return daemon.desktop_pointer.send(peer, p);
    }
    #[cfg(any(target_vendor = "apple", target_env = "ohos", target_os = "linux"))]
    if let Action::Keyboard(k) = action {
        return daemon.desktop_pointer.keyboard(peer, k);
    }
    #[cfg(not(any(
        windows,
        target_os = "linux",
        target_env = "ohos",
        target_vendor = "apple"
    )))]
    let _ = peer;
    let _slot = daemon.desktop_slot.try_acquire().map_err(|_| {
        Error::Busy(muster_agent::display!(
            daemon_errors::LOCAL_DESKTOP_SESSION_ALREADY_OPEN
        ))
    })?;
    tokio::select! {
        biased;
        _ = events.cancelled().cancelled() => Ok(()),
        result = async {
            match action {
                #[cfg(any(target_vendor="apple", target_env="ohos", target_os="linux"))]
                Action::ViewVideo(view) if view.session != 0 => {
                    let settings = view.settings.filter(|s| s.valid())
                        .ok_or_else(|| Error::Invalid(muster_agent::display!(daemon_errors::INVALID_VIDEO_SETTINGS)))?;
                    #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
                    engine::program("muster-moonlight")?;
                    apple_viewer::view(daemon, peer, view.session, settings, &events).await
                }
                #[cfg(any(target_vendor="apple", target_env="ohos"))]
                Action::ViewNative(id) if id != 0 => native::view(daemon, peer, id, v1::DesktopStreamSettings::ORIGINAL, &events).await,
                #[cfg(any(target_vendor="apple", target_env="ohos"))]
                Action::ViewConfigured(view) if view.session != 0 => {
                    let settings = view.settings.filter(|s| s.valid())
                        .ok_or_else(|| Error::Invalid(muster_agent::display!(daemon_errors::UNSUPPORTED_DESKTOP_STREAM_SETTINGS)))?;
                    native::view(daemon, peer, view.session, settings, &events).await
                }
                #[cfg(windows)]
                Action::ViewInWindow(hwnd) if hwnd != 0 => viewer::view(daemon, peer, hwnd, None, &events).await,
                #[cfg(windows)]
                Action::ViewConfiguredWindow(view) if view.window != 0 => {
                    let settings = view.settings.filter(|s| s.valid())
                        .ok_or_else(|| Error::Invalid(muster_agent::display!(daemon_errors::UNSUPPORTED_DESKTOP_STREAM_SETTINGS)))?;
                    viewer::view(daemon, peer, view.window, Some(settings), &events).await
                }
                _ => Err(Error::Unavailable(muster_agent::display!(daemon_errors::DESKTOP_ACTION_UNAVAILABLE_PLATFORM))),
            }
        } => result,
    }
}

pub(super) fn available() -> (bool, bool) {
    #[cfg(target_os = "macos")]
    return (
        engine::program(host::CAPTURE_HOST).is_ok(),
        engine::program("muster-moonlight").is_ok(),
    );
    #[cfg(windows)]
    return (
        engine::program(host::CAPTURE_HOST).is_ok(),
        engine::program(viewer::MOONLIGHT).is_ok(),
    );
    #[cfg(any(target_os = "ios", target_env = "ohos"))]
    return (false, true);
    #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
    return (false, engine::program("muster-moonlight").is_ok());
    #[cfg(not(any(
        windows,
        target_os = "linux",
        target_env = "ohos",
        target_vendor = "apple"
    )))]
    (false, false)
}

#[cfg(any(target_vendor = "apple", target_env = "ohos", target_os = "linux"))]
mod apple_viewer;
#[cfg(any(
    windows,
    target_os = "linux",
    target_env = "ohos",
    target_vendor = "apple"
))]
mod handshake;
#[cfg(any(target_vendor = "apple", target_env = "ohos", target_os = "linux"))]
pub(crate) mod native;
