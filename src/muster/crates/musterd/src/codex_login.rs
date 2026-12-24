//! Per-user Codex launcher settings. Only the old, exact per-user job
//! migrates automatically. Never transfer its opt-in to another executable.
use std::{ffi::OsStr, io, path::Path};
#[cfg(target_os = "macos")]
use std::{fs, io::Write, process::Command};

#[cfg(target_os = "macos")]
const LABEL: &str = "dev.linsheng.muster.codex-ipc";
const KEY: &str = "CODEX_CLI_PATH";

#[derive(Clone, Copy, PartialEq, Debug)]
enum State {
    Unset,
    Ours,
    #[cfg(target_os = "macos")]
    Legacy,
    Other,
}

fn state(current: Option<&OsStr>, exe: &Path) -> State {
    match current {
        None => State::Unset,
        Some(value) if value == exe.as_os_str() => State::Ours,
        _ => State::Other,
    }
}

fn conflict() -> io::Error {
    io::Error::other("Another CODEX_CLI_PATH is configured. Left it unchanged.")
}

#[cfg(windows)]
pub fn configure(action: &str, exe: &Path) -> io::Result<()> {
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
fn legacy(dir: &Path) -> io::Result<std::path::PathBuf> {
    Ok(dir
        .parent()
        .ok_or_else(|| io::Error::other("Missing Library"))?
        .join("Application Support/Muster/Helpers/muster-codex-desktop"))
}

#[cfg(target_os = "macos")]
fn installed(dir: &Path, exe: &Path) -> io::Result<State> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let path = dir.join(format!("{LABEL}.plist"));
    let invalid = || io::Error::other("Unrecognized launch agent. Left it unchanged.");
    let file = match fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(State::Unset),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    // SAFETY: geteuid takes no arguments.
    if !meta.is_file()
        || meta.uid() != unsafe { libc::geteuid() }
        || meta.mode() & 0o022 != 0
        || meta.len() > 8192
    {
        return Err(invalid());
    }
    use std::io::Read;
    let mut bytes = Vec::new();
    file.take(8193).read_to_end(&mut bytes)?;
    if bytes == login_job(&legacy(dir)?)?.as_bytes() {
        Ok(State::Legacy)
    } else if bytes == login_job(exe)?.as_bytes() {
        Ok(State::Ours)
    } else {
        Err(invalid())
    }
}

#[cfg(target_os = "macos")]
fn launchctl(args: &[&str]) -> io::Result<String> {
    let output = Command::new("/bin/launchctl").args(args).output()?;
    if !output.status.success() {
        return Err(io::Error::other("Cannot read launch environment"));
    }
    Ok(String::from_utf8(output.stdout)
        .map_err(io::Error::other)?
        .trim_end_matches('\n')
        .to_owned())
}

#[cfg(target_os = "macos")]
fn current(dir: &Path, exe: &Path) -> io::Result<State> {
    let value = launchctl(&["getenv", KEY])?;
    if OsStr::new(&value) == legacy(dir)?.as_os_str() {
        return Ok(State::Legacy);
    }
    Ok(state(
        (!value.is_empty()).then_some(OsStr::new(&value)),
        exe,
    ))
}

/// Called only by the installed daemon in the default user profile.
#[cfg(target_os = "macos")]
pub(crate) fn migrate() -> io::Result<()> {
    configure(
        "migrate",
        Path::new("/Applications/Muster.app/Contents/Helpers/muster-codex-desktop"),
    )
}

#[cfg(target_os = "macos")]
pub fn configure(action: &str, exe: &Path) -> io::Result<()> {
    let dir = std::env::home_dir()
        .ok_or_else(|| io::Error::other("Missing user home"))?
        .join("Library/LaunchAgents");
    if action == "migrate"
        && !dir.join(format!("{LABEL}.plist")).try_exists()?
        && std::env::var_os(KEY).as_deref() != Some(legacy(&dir)?.as_os_str())
    {
        return Ok(());
    }
    let scope = launchctl(&["managername"])?;
    if action == "status" {
        println!("Launch domain: {scope} (only Aqua reflects desktop apps)");
    } else if scope != "Aqua" {
        return Err(io::Error::other(
            "Run from the user's graphical login session",
        ));
    }
    let before = current(&dir, exe)?;
    apply(action, exe, &dir, before, |enable| {
        if current(&dir, exe)? != before {
            return Err(conflict());
        }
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
    let path = dir.join(format!("{LABEL}.plist"));
    let job = installed(dir, exe)?;
    match action {
        "status" => {
            println!("Login agent: {job:?}, launch override: {current:?}");
            Ok(())
        }
        "login" if job != State::Ours => Ok(()),
        "enable" | "login" => {
            if current == State::Other || exe == legacy(dir)? {
                return Err(conflict());
            }
            if job == State::Ours {
                return if current == State::Ours {
                    Ok(())
                } else {
                    change(true)
                };
            }
            fs::create_dir_all(dir)?;
            let mut new = tempfile::NamedTempFile::new_in(dir)?;
            new.write_all(login_job(exe)?.as_bytes())?;
            if job == State::Legacy {
                if installed(dir, exe)? != State::Legacy {
                    return Err(conflict());
                }
                new.persist(&path).map_err(|e| e.error)?;
            } else {
                new.persist_noclobber(&path).map_err(|e| e.error)?;
            }
            if current != State::Ours
                && let Err(e) = change(true)
            {
                if installed(dir, exe)? == State::Ours {
                    if job == State::Legacy {
                        let mut restore = tempfile::NamedTempFile::new_in(dir)?;
                        restore.write_all(login_job(&legacy(dir)?)?.as_bytes())?;
                        restore.persist(path).map_err(|e| e.error)?;
                    } else {
                        fs::remove_file(path)?;
                    }
                }
                return Err(e);
            }
            Ok(())
        }
        // A previous removal from a background login may have left the GUI
        // environment behind. Never remove the current bundle's login job.
        "migrate" if job != State::Legacy => {
            if current == State::Legacy {
                change(false)?;
            }
            Ok(())
        }
        "migrate" | "disable" => {
            if current == State::Legacy || (action == "disable" && current == State::Ours) {
                change(false)?;
            }
            if job != State::Unset {
                if installed(dir, exe)? != job {
                    return Err(conflict());
                }
                fs::remove_file(path)?;
            }
            if job == State::Legacy {
                log::info!("Retired legacy Codex login override. Reopen ChatGPT when idle.");
            }
            Ok(())
        }
        _ => Err(io::Error::other("Unknown launcher action")),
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

    #[cfg(target_os = "macos")]
    #[test]
    fn legacy_login_is_retired_without_transferring_consent() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("Library/LaunchAgents");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join(format!("{LABEL}.plist"));
        let exe = Path::new("/Apps/Test/relay");
        let old = root
            .path()
            .join("Library/Application Support/Muster/Helpers/muster-codex-desktop");
        let original = login_job(&old).unwrap();
        let never = |_| -> io::Result<()> { panic!("unexpected mutation") };
        fs::write(&path, &original).unwrap();
        assert_eq!(installed(&dir, exe).unwrap(), State::Legacy);
        for action in ["status", "login"] {
            apply(action, exe, &dir, State::Legacy, never).unwrap();
            assert_eq!(fs::read_to_string(&path).unwrap(), original);
        }
        assert!(apply("enable", exe, &dir, State::Other, never).is_err());
        assert!(apply("migrate", exe, &dir, State::Legacy, |_| Err(conflict())).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        apply("migrate", exe, &dir, State::Legacy, |on| {
            assert!(!on);
            Ok(())
        })
        .unwrap();
        assert!(!path.exists());
        apply("migrate", exe, &dir, State::Unset, never).unwrap();
        apply("migrate", exe, &dir, State::Legacy, |on| {
            assert!(!on);
            Ok(())
        })
        .unwrap();
        for action in ["migrate", "disable"] {
            fs::write(&path, &original).unwrap();
            apply(action, exe, &dir, State::Other, never).unwrap();
            assert!(!path.exists());
        }
        fs::write(&path, &original).unwrap();
        assert!(apply("enable", exe, &dir, State::Legacy, |_| Err(conflict())).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        apply("enable", exe, &dir, State::Legacy, |on| {
            assert!(on);
            Ok(())
        })
        .unwrap();
        apply("migrate", exe, &dir, State::Ours, never).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), login_job(exe).unwrap());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn lookalike_and_symlink_jobs_are_never_migrated() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let file = dir.join(format!("{LABEL}.plist"));
        let exe = Path::new("/Apps/Test/relay");
        let never = |_| -> io::Result<()> { panic!("unexpected mutation") };
        let original = login_job(&legacy(dir).unwrap()).unwrap();
        for other in [
            original.replace("login</string>", "other</string>"),
            original.replace("Helpers/", "Other/"),
        ] {
            fs::write(&file, &other).unwrap();
            assert!(apply("migrate", exe, dir, State::Legacy, never).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), other);
        }
        let target = dir.join("fixture");
        fs::rename(&file, &target).unwrap();
        fs::write(&target, &original).unwrap();
        std::os::unix::fs::symlink(&target, &file).unwrap();
        assert!(apply("migrate", exe, dir, State::Legacy, never).is_err());
        assert!(file.is_symlink());
        assert_eq!(fs::read_to_string(target).unwrap(), original);
    }
}
