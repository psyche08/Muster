//! Local, opt-in terminal startup for Orca (ADR 0486).
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
use std::path::Path;

const MARKER: &str = ".orca/muster-separate-history";
const BOUNDARY: &str = "Muster Orca history"; // i18n: fixed shell fragment identifier
const FRAGMENT: &str = r#"# >>> Muster Orca history >>>
if [[ -n ${ORCA_TERMINAL_HANDLE:-} && -n ${ORCA_PANE_KEY:-} ]]; then
  if [[ -d "$HOME/.orca/muster-separate-history" ]]; then
    export CODEX_HOME="$HOME/.orca/codex"
    export CLAUDE_CONFIG_DIR="$HOME/.orca/claude"
  else
    if [[ ${CODEX_HOME:-} == "$HOME/.orca/codex" ]]; then unset CODEX_HOME; fi
    if [[ ${CLAUDE_CONFIG_DIR:-} == "$HOME/.orca/claude" ]]; then unset CLAUDE_CONFIG_DIR; fi
  fi
fi
# <<< Muster Orca history <<<
"#;

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn safe(m: &fs::Metadata, user: u32) -> bool {
    m.uid() == user && m.mode() & 0o022 == 0
}

fn directory(path: &Path, user: u32, private: bool) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => (),
        Err(e) => return Err(e),
    }
    let m = path.symlink_metadata()?;
    if !m.is_dir() || !safe(&m, user) || (private && m.mode() & 0o077 != 0) {
        return Err(invalid());
    }
    Ok(())
}

fn startup(home: &Path, user: u32, install: bool) -> io::Result<bool> {
    let mut file = OpenOptions::new()
        .read(true)
        .create(install)
        .append(install)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(home.join(".zshrc"))?;
    let m = file.metadata()?;
    if !m.is_file() || m.nlink() != 1 || !safe(&m, user) {
        return Err(invalid());
    }
    const MAX: u64 = 1024 * 1024;
    let mut text = String::new();
    (&file).take(MAX + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX || file.metadata()?.len() != text.len() as u64 {
        return Err(invalid());
    }
    if text.matches(BOUNDARY).count() == 2 && text.contains(FRAGMENT) {
        return Ok(true);
    }
    if text.contains(BOUNDARY) || text.trim_end_matches('\n').ends_with('\\') {
        return Err(invalid());
    }
    if install {
        // One append. Never rewrite user content or interpolate paths into code.
        file.write_all(format!("\n{FRAGMENT}").as_bytes())?;
        file.sync_data()?;
    }
    Ok(install)
}

pub(crate) fn enabled(home: &Path) -> bool {
    home.join(MARKER)
        .symlink_metadata()
        .is_ok_and(|m| m.is_dir())
        && home
            .metadata()
            .is_ok_and(|m| startup(home, m.uid(), false).unwrap_or(false))
}

pub(crate) fn set(home: &Path, on: bool) -> io::Result<()> {
    let user = home.metadata()?.uid();
    if on {
        directory(&home.join(".orca"), user, false)?;
        for agent in ["codex", "claude"] {
            directory(&home.join(".orca").join(agent), user, true)?;
        }
        startup(home, user, true)?;
        directory(&home.join(MARKER), user, true)?;
    } else {
        let parent = home.join(".orca");
        if let Ok(m) = parent.symlink_metadata()
            && (!m.is_dir() || !safe(&m, user))
        {
            return Err(invalid());
        }
        // Only the empty switch directory belongs to Muster.
        match fs::remove_dir(home.join(MARKER)) {
            Ok(()) => (),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
    }
    if enabled(home) != on {
        return Err(invalid());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn orca_history_is_off_until_enabled_and_preserves_sessions() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        let rc = home.join(".zshrc");
        assert!(!enabled(home));
        assert!(!rc.exists());
        fs::write(&rc, "# owner's settings").unwrap();
        set(home, true).unwrap();
        set(home, true).unwrap();
        assert!(enabled(home));
        assert_eq!(
            fs::read_to_string(&rc).unwrap(),
            format!("# owner's settings\n{FRAGMENT}")
        );
        let old = home.join(".orca/codex/existing");
        fs::write(&old, "retained").unwrap();
        set(home, false).unwrap();
        assert!(!enabled(home));
        assert_eq!(fs::read_to_string(old).unwrap(), "retained");
        assert!(home.join(".orca/claude").is_dir());
        set(home, true).unwrap();
        assert!(enabled(home));
    }

    #[test]
    fn orca_history_refuses_links_and_partial_blocks() {
        let root = tempfile::tempdir().unwrap();
        let home = root.path();
        let rc = home.join(".zshrc");
        let other = home.join("other");
        fs::write(&other, "unchanged").unwrap();
        std::os::unix::fs::symlink(&other, &rc).unwrap();
        assert!(set(home, true).is_err());
        assert_eq!(fs::read_to_string(other).unwrap(), "unchanged");
        fs::remove_file(&rc).unwrap();
        fs::write(&rc, BOUNDARY).unwrap();
        assert!(set(home, true).is_err());
        assert!(!enabled(home));
        assert_eq!(fs::read_to_string(rc).unwrap(), BOUNDARY);
    }
}
