//! The administrator's switch for test versions on this PC (ADR 0021). Only
//! the installed `muster-update.exe`, elevated, turns it on, and it takes no
//! key, address or file from its caller.
use super::os;
use muster_local::admin_switch::AdminSwitch;
use std::io;

/// Exists while test versions are allowed. The installer removes it with the
/// product.
const SWITCH: AdminSwitch = AdminSwitch::new(r"SOFTWARE\Muster\TestUpdates");
/// The option of `muster-update.exe` that turns the switch on or off.
pub(super) const OPTION: &str = "--test-updates";

/// Whether the service and the app accept the test feed now.
pub(super) fn on() -> bool {
    super::TEST.is_available() && SWITCH.state().unwrap_or(false)
}

/// Whether Settings offers the switch, and how it stands. Absent for a copy of
/// Muster that Windows Installer does not manage, for a build without a test
/// key, and when the switch cannot be read.
pub fn state() -> Option<bool> {
    (super::TEST.is_available() && os::installed().ok()?.is_some()).then(|| SWITCH.state().ok())?
}

/// Turns the switch on or off for the app. Blocks while Windows asks for the
/// approval; returns the state afterwards.
pub fn request(on: bool) -> io::Result<bool> {
    let installed = os::installed()
        .map_err(io::Error::other)?
        .ok_or(io::ErrorKind::Unsupported)?;
    let updater = installed.app.with_file_name("muster-update.exe");
    SWITCH.request(on, &updater, OPTION)
}

/// The switch alone, for an app that offers it. Absent when it cannot be read.
pub fn allowed() -> Option<bool> {
    SWITCH.state().ok()
}

/// Turns the switch on or off in this elevated process. Never on in a build
/// that has nothing to allow: Settings could not show it there, and a later
/// build would find it on.
pub(super) fn set(on: bool) -> io::Result<()> {
    if !on {
        return SWITCH.turn_off();
    }
    if !super::TEST.is_available() {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let account = os::enrolled_account().ok_or(io::ErrorKind::NotFound)?;
    SWITCH.turn_on(&account)
}
