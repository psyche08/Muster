//! Whether the SYSTEM helper may publish pixels of the secure desktop.
//!
//! The helper collects an [`Observation`] at least every 50 ms and again
//! before it publishes a frame. Only an elevation prompt drawn by
//! `consent.exe` in the lease's own unlocked console session passes. The
//! Ctrl+Alt+Del screen, the sign-in UI and any unidentified window are
//! withheld. A lock, a session change or the return of the ordinary desktop
//! ends the helper.

/// The process that owns a window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    /// Full image path as Windows reports it.
    pub image: String,
    pub session: u32,
    /// The process token belongs to LocalSystem.
    pub system: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Observation {
    /// Session of the helper process itself.
    pub own_session: u32,
    /// Console session the service named when it started the helper.
    pub lease_session: u32,
    /// `WTSGetActiveConsoleSessionId`, without its "none" values.
    pub console_session: Option<u32>,
    /// `Some(true)` only for an active, signed-in, unlocked lease session.
    pub unlocked: Option<bool>,
    /// Name of the input desktop of `WinSta0`.
    pub input_desktop: Option<String>,
    /// Owner of the foreground window on the input desktop.
    pub foreground: Option<Process>,
    /// A visible top-level window of `LogonUI.exe` exists on the input desktop.
    pub logon_ui_visible: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Publish the current frame.
    Capture,
    /// Publish no pixels; keep watching.
    Withhold,
    /// Stop the helper.
    Exit,
}

/// Decide what the helper may do. `consent` is the full path of
/// `%SystemRoot%\System32\consent.exe` on this machine.
pub fn evaluate(o: &Observation, consent: &str) -> Verdict {
    if o.lease_session == 0
        || o.own_session != o.lease_session
        || o.console_session != Some(o.lease_session)
        || o.unlocked != Some(true)
    {
        return Verdict::Exit;
    }
    match o.input_desktop.as_deref() {
        Some(name) if name.eq_ignore_ascii_case("Default") => return Verdict::Exit,
        Some(name) if name.eq_ignore_ascii_case("Winlogon") => {}
        _ => return Verdict::Withhold,
    }
    let prompt = o
        .foreground
        .as_ref()
        .is_some_and(|p| p.system && p.session == o.lease_session && same_path(&p.image, consent));
    if prompt && !o.logon_ui_visible {
        Verdict::Capture
    } else {
        Verdict::Withhold
    }
}

/// Compare two Windows paths case-insensitively, ignoring a `\\?\` prefix
/// and the separator style.
pub fn same_path(a: &str, b: &str) -> bool {
    fn plain(p: &str) -> String {
        let p = p.trim();
        let p = p.strip_prefix(r"\\?\").unwrap_or(p);
        p.replace('/', "\\").to_ascii_lowercase()
    }
    let (a, b) = (plain(a), plain(b));
    !a.is_empty() && a == b
}

/// Whether `image` names the system `LogonUI.exe` beside `consent`.
pub fn is_logon_ui(image: &str, consent: &str) -> bool {
    let Some(dir) = consent.rfind(['\\', '/']).map(|i| &consent[..i]) else {
        return false;
    };
    same_path(image, &format!("{dir}\\LogonUI.exe"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONSENT: &str = r"C:\WINDOWS\system32\consent.exe";

    fn prompt() -> Observation {
        Observation {
            own_session: 2,
            lease_session: 2,
            console_session: Some(2),
            unlocked: Some(true),
            input_desktop: Some("Winlogon".into()),
            foreground: Some(Process {
                image: r"C:\Windows\System32\consent.exe".into(),
                session: 2,
                system: true,
            }),
            logon_ui_visible: false,
        }
    }

    #[test]
    fn consent_prompt_in_the_unlocked_lease_session_is_captured() {
        assert_eq!(evaluate(&prompt(), CONSENT), Verdict::Capture);
        let mut o = prompt();
        o.input_desktop = Some("WINLOGON".into());
        o.foreground.as_mut().unwrap().image = r"\\?\c:/windows/system32/CONSENT.EXE".into();
        assert_eq!(evaluate(&o, CONSENT), Verdict::Capture);
    }

    #[test]
    fn session_lock_and_console_changes_end_the_helper() {
        let cases: [fn(&mut Observation); 7] = [
            |o| o.unlocked = Some(false),
            |o| o.unlocked = None,
            |o| o.console_session = None,
            |o| o.console_session = Some(3),
            |o| o.own_session = 3,
            |o| {
                o.lease_session = 0;
                o.own_session = 0;
                o.console_session = Some(0);
            },
            |o| o.input_desktop = Some("default".into()),
        ];
        for change in cases {
            let mut o = prompt();
            change(&mut o);
            assert_eq!(evaluate(&o, CONSENT), Verdict::Exit, "{o:?}");
        }
    }

    #[test]
    fn other_secure_surfaces_are_withheld() {
        let cases: [fn(&mut Observation); 8] = [
            |o| o.input_desktop = None,
            |o| o.input_desktop = Some("Screen-saver".into()),
            |o| o.foreground = None,
            |o| o.logon_ui_visible = true,
            |o| o.foreground.as_mut().unwrap().system = false,
            |o| o.foreground.as_mut().unwrap().session = 1,
            |o| o.foreground.as_mut().unwrap().image = r"C:\Windows\System32\LogonUI.exe".into(),
            |o| o.foreground.as_mut().unwrap().image = r"C:\Users\Public\consent.exe".into(),
        ];
        for change in cases {
            let mut o = prompt();
            change(&mut o);
            assert_eq!(evaluate(&o, CONSENT), Verdict::Withhold, "{o:?}");
        }
    }

    #[test]
    fn logon_ui_is_recognized_only_in_the_system_directory() {
        assert!(is_logon_ui(r"C:\Windows\System32\LogonUI.exe", CONSENT));
        assert!(!is_logon_ui(r"C:\Temp\LogonUI.exe", CONSENT));
        assert!(!is_logon_ui("", CONSENT));
        assert!(!same_path("", ""));
    }
}
