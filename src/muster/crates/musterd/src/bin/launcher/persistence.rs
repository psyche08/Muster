//! Explicit per-user setup. Never change an override belonging to another
//! launcher, including one set after this relay was enabled.
use std::{ffi::OsStr, io, path::Path};

const KEY: &str = "CODEX_CLI_PATH";

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Unset,
    Ours,
    Other,
}

fn state(current: Option<&OsStr>, exe: &Path) -> State {
    match current {
        None => State::Unset,
        Some(value) if value == exe.as_os_str() => State::Ours,
        _ => State::Other,
    }
}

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
    configure(action, &exe)
}

fn conflict() -> io::Error {
    io::Error::other("Another CODEX_CLI_PATH is configured. Left it unchanged.")
}

#[cfg(windows)]
fn configure(action: &str, exe: &Path) -> io::Result<()> {
    use std::ffi::OsString;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use winreg::{RegKey, enums::*};
    let access = if action == "status" {
        KEY_READ
    } else {
        KEY_READ | KEY_SET_VALUE
    };
    let user = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags("Environment", access)?;
    let value = match user.get_value::<OsString, _>(KEY) {
        Ok(v) => Some(v),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let current = state(value.as_deref(), exe);
    if action == "status" {
        println!("User startup override: {current:?}");
        return Ok(());
    }
    match (action, current) {
        (_, State::Other) => return Err(conflict()),
        ("enable", State::Unset) => {
            if state(std::env::var_os(KEY).as_deref(), exe) == State::Other {
                return Err(conflict());
            }
            user.set_value(KEY, &exe.as_os_str().to_os_string())?;
        }
        ("disable", State::Ours) => user.delete_value(KEY)?,
        _ => return Ok(()),
    }
    let environment: Vec<u16> = "Environment".encode_utf16().chain([0]).collect();
    // SAFETY: synchronous system notification with a live NUL-terminated string.
    unsafe {
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            environment.as_ptr() as _,
            SMTO_ABORTIFHUNG,
            1000,
            std::ptr::null_mut(),
        );
    }
    Ok(())
}

#[cfg(target_os = "macos")]
const LABEL: &str = "dev.linsheng.muster.codex-ipc";

#[cfg(target_os = "macos")]
fn login_job(exe: &Path) -> io::Result<String> {
    let path = exe
        .to_str()
        .filter(|p| !p.chars().any(char::is_control))
        .ok_or_else(|| io::Error::other("Invalid launcher path"))?
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    Ok(format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
<key>Label</key><string>{LABEL}</string>
<key>ProgramArguments</key><array><string>{path}</string><string>--muster-ipc</string><string>login</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>
"#
    ))
}

#[cfg(target_os = "macos")]
fn configure(action: &str, exe: &Path) -> io::Result<()> {
    use std::process::Command;
    let dir = std::env::home_dir()
        .ok_or_else(|| io::Error::other("Missing user home"))?
        .join("Library/LaunchAgents");
    let mut ctl = Command::new("/bin/launchctl");
    let output = ctl.args(["getenv", KEY]).output()?;
    if !output.status.success() {
        return Err(io::Error::other("Cannot read launch environment"));
    }
    let value = String::from_utf8(output.stdout).map_err(io::Error::other)?;
    let value = value.trim_end_matches('\n');
    let current = state((!value.is_empty()).then_some(OsStr::new(value)), exe);
    apply(action, exe, &dir, current, |enable| {
        let mut command = Command::new("/bin/launchctl");
        if enable {
            command.args(["setenv", KEY]).arg(exe);
        } else {
            command.args(["unsetenv", KEY]);
        }
        if !command.status()?.success() {
            return Err(io::Error::other("Cannot update launch environment"));
        }
        Ok(())
    })
}

#[cfg(target_os = "macos")]
fn apply(
    action: &str,
    exe: &Path,
    dir: &Path,
    current: State,
    change: impl FnOnce(bool) -> io::Result<()>,
) -> io::Result<()> {
    use std::{fs, io::Write};
    let job = login_job(exe)?;
    let path = dir.join(format!("{LABEL}.plist"));
    let installed = match fs::read(&path) {
        Ok(bytes) if bytes == job.as_bytes() && fs::symlink_metadata(&path)?.is_file() => true,
        Ok(_) => {
            return Err(io::Error::other(
                "Unrecognized launch agent. Left it unchanged.",
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    match action {
        "status" => {
            println!("Login agent: {installed}, launch override: {current:?}");
            Ok(())
        }
        "enable" | "login" => {
            if action == "login" && !installed {
                return Ok(());
            }
            if current == State::Other {
                return Err(conflict());
            }
            if !installed {
                fs::create_dir_all(dir)?;
                let mut new = tempfile::NamedTempFile::new_in(dir)?;
                new.write_all(job.as_bytes())?;
                new.persist_noclobber(&path).map_err(|e| e.error)?;
            }
            if current == State::Ours {
                return Ok(());
            }
            let result = change(true);
            if result.is_err() && !installed {
                fs::remove_file(path)?;
            }
            result
        }
        "disable" => {
            if installed {
                fs::remove_file(path)?;
            }
            if current != State::Ours {
                return Ok(());
            }
            change(false)
        }
        _ => unreachable!(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn distinguishes_foreign_overrides() {
        let path = Path::new("Muster/relay");
        assert_eq!(state(None, path), State::Unset);
        assert_eq!(state(Some(path.as_os_str()), path), State::Ours);
        assert_eq!(state(Some(OsStr::new("Other/relay")), path), State::Other);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn login_persistence_round_trip_and_conflicts() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let exe = Path::new("/Apps/Test/relay");
        let path = dir.join(format!("{LABEL}.plist"));
        let never = |_| -> io::Result<()> { panic!("unexpected environment change") };
        assert!(apply("enable", exe, dir, State::Other, never).is_err());
        assert!(
            apply("enable", exe, dir, State::Unset, |_| Err(io::Error::other(
                "failed"
            )))
            .is_err()
        );
        assert!(!path.exists());
        let on = |flag: bool| {
            assert!(flag);
            Ok(())
        };
        apply("enable", exe, dir, State::Unset, on).unwrap();
        assert!(path.is_file());
        apply("enable", exe, dir, State::Ours, never).unwrap();
        apply("login", exe, dir, State::Unset, on).unwrap();
        assert!(apply("login", exe, dir, State::Other, never).is_err());
        apply("disable", exe, dir, State::Ours, |flag| {
            assert!(!flag);
            Ok(())
        })
        .unwrap();
        assert!(!path.exists());
        apply("login", exe, dir, State::Unset, never).unwrap();
        std::fs::write(&path, b"other").unwrap();
        assert!(apply("disable", exe, dir, State::Other, never).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"other");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn login_job_reapplies_only_own_launch_path() {
        let xml = login_job(Path::new("/Apps/A & B/relay")).unwrap();
        assert!(xml.contains("/Apps/A &amp; B/relay"));
        assert!(xml.contains("<string>login</string>"));
        assert!(login_job(Path::new("x\ny")).is_err());
    }
}
