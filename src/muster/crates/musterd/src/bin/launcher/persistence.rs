//! Explicit per-user setup. Never change an override belonging to another
//! launcher, including one set after this relay was enabled.
use std::{ffi::OsStr, io};

pub fn manage(action: &OsStr) -> io::Result<()> {
    let action = action.to_str().unwrap_or_default();
    if !matches!(action, "enable" | "disable" | "status")
        && !(cfg!(target_os = "macos") && action == "login")
    {
        return Err(io::Error::other("Use --muster-ipc enable|disable|status"));
    }
    let exe = std::env::current_exe()?;
    if matches!(action, "enable" | "login") && !super::cli()?.is_file() {
        return Err(io::Error::other("Missing desktop CLI"));
    }
    musterd::codex_login::configure(action, &exe)
}
