//! Lock state of the interactive session that owns this daemon, including RDP.
use windows_sys::Win32::System::RemoteDesktop::*;

pub(crate) mod chat;
mod claude_code;
pub(crate) mod code;
mod link_clipboard;
pub mod procs;
mod provider;
mod visit;
pub use provider::signed_codex_cli;
pub mod secret;
pub mod terminal;
pub struct Windows;

/// An elevated batch logon must never offer the user's full Terminal or Agent services.
pub fn require_ordinary_user() -> std::io::Result<()> {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{Security::*, System::Threading::*};
    unsafe {
        let mut raw = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut raw) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let token = OwnedHandle::from_raw_handle(raw);
        let mut elevation = TOKEN_ELEVATION::default();
        let mut bytes = 0;
        if GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of_val(&elevation) as u32,
            &mut bytes,
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        let mut sid = [0u32; SECURITY_MAX_SID_SIZE as usize / 4];
        let mut size = size_of_val(&sid) as u32;
        let mut admin = 0;
        if CreateWellKnownSid(
            WinBuiltinAdministratorsSid,
            std::ptr::null_mut(),
            sid.as_mut_ptr().cast(),
            &mut size,
        ) == 0
            || CheckTokenMembership(
                std::ptr::null_mut(),
                sid.as_ptr().cast_mut().cast(),
                &mut admin,
            ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        if elevation.TokenIsElevated != 0 || admin != 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "enrolled musterd requires a non-administrative user token",
            ));
        }
        Ok(())
    }
}
fn session() -> Option<WTSINFOEX_LEVEL1_W> {
    let mut buffer = std::ptr::null_mut();
    let mut size = 0;
    unsafe {
        if WTSQuerySessionInformationW(
            std::ptr::null_mut(),
            WTS_CURRENT_SESSION,
            WTSSessionInfoEx,
            &mut buffer,
            &mut size,
        ) == 0
        {
            return None;
        }
        let result = if size as usize >= size_of::<WTSINFOEXW>() {
            let info = &*buffer.cast::<WTSINFOEXW>();
            (info.Level == 1).then_some(info.Data.WTSInfoExLevel1)
        } else {
            None
        };
        WTSFreeMemory(buffer.cast());
        result
    }
}

fn physical_lock_state(s: &WTSINFOEX_LEVEL1_W, console: u32) -> Option<bool> {
    if console == 0
        || console == u32::MAX
        || s.SessionId != console
        || s.SessionState != WTSActive
        || s.UserName[0] == 0
    {
        return None;
    }
    match s.SessionFlags as u32 {
        WTS_SESSIONSTATE_UNLOCK => Some(false),
        WTS_SESSIONSTATE_LOCK => Some(true),
        _ => None,
    }
}

/// Lock state of the caller's signed-in physical console, if known.
pub fn physical_console_locked() -> Option<bool> {
    physical_lock_state(&session()?, unsafe { WTSGetActiveConsoleSessionId() })
}

impl crate::Platform for Windows {
    fn accessibility(&self) -> Option<bool> {
        Some(!crate::Platform::locked(self))
    }
    fn debug(&self, what: &str, arg: &str) -> Result<String, String> {
        match what {
            "ax-chat" => crate::native_chat::diagnostic(arg),
            // Counts and flags only (ADR 0005).
            "ax-code" => match arg.trim() {
                "" | "Codex" => code::diagnostic(),
                "Claude" => claude_code::diagnostic(),
                _ => Err("ax-code takes Codex or Claude".into()),
            },
            _ => Err(format!("no Windows diagnostic {what:?}")),
        }
    }
    fn locked(&self) -> bool {
        !session().is_some_and(|s| {
            s.SessionState == WTSActive && s.SessionFlags as u32 == WTS_SESSIONSTATE_UNLOCK
        })
    }
    fn on_console(&self) -> bool {
        session().is_some_and(|s| s.SessionState == WTSActive)
    }
}

pub fn desktop_pixels() -> Option<(u32, u32)> {
    use windows_sys::Win32::Graphics::Gdi::{
        DEVMODEW, ENUM_CURRENT_SETTINGS, EnumDisplaySettingsW,
    };
    let mut mode: DEVMODEW = unsafe { std::mem::zeroed() };
    mode.dmSize = size_of::<DEVMODEW>() as u16;
    (unsafe { EnumDisplaySettingsW(std::ptr::null(), ENUM_CURRENT_SETTINGS, &mut mode) } != 0)
        .then_some((mode.dmPelsWidth, mode.dmPelsHeight))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_physical_lock_from_disconnected_or_unknown() {
        let mut session = WTSINFOEX_LEVEL1_W {
            SessionId: 7,
            SessionState: WTSActive,
            SessionFlags: WTS_SESSIONSTATE_UNLOCK as i32,
            ..Default::default()
        };
        assert_eq!(physical_lock_state(&session, 7), None);
        session.UserName[0] = u16::from(b'A');
        assert_eq!(physical_lock_state(&session, 7), Some(false));
        assert_eq!(physical_lock_state(&session, 8), None);
        assert_eq!(physical_lock_state(&session, u32::MAX), None);
        session.SessionFlags = WTS_SESSIONSTATE_LOCK as i32;
        assert_eq!(physical_lock_state(&session, 7), Some(true));
        session.SessionFlags = WTS_SESSIONSTATE_UNKNOWN as i32;
        assert_eq!(physical_lock_state(&session, 7), None);
        session.SessionFlags = WTS_SESSIONSTATE_UNLOCK as i32;
        session.SessionState = WTSDisconnected;
        assert_eq!(physical_lock_state(&session, 7), None);
    }
}
