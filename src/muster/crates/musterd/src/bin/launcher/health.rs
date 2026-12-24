//! macOS launcher diagnostics (ADR 0005). Records are never routing inputs.
use super::{IpcIssue, Path, fs, io};
use muster_agent::codex_writer::probe;

pub(super) fn signed(pid: u32) -> bool {
    muster_platform::macos::codesign::process_satisfies(
        pid,
        &format!(
            "anchor apple generic and identifier \"codex\" and certificate leaf[subject.OU] = \"{}\"",
            muster_core::apps::CODEX.team_id
        ),
    )
}

fn record(dir: &Path, issue: Option<IpcIssue>) -> io::Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut file, &issue)?;
    file.persist(dir.join("last-launch.json"))
        .map_err(|e| e.error)?;
    Ok(())
}

// The caller holds the exclusive lock on this user's private directory.
pub(super) fn note(path: &Path, issue: Option<IpcIssue>) {
    if let Some(reason) = issue {
        eprintln!("Muster: using desktop stdio ({reason:?}).");
    }
    if let Some(dir) = path.parent() {
        let _ = record(dir, issue);
    }
}

pub(super) fn status() -> io::Result<()> {
    let cli = super::cli()?;
    if !cli.is_file() {
        println!("Bundled Codex CLI missing. Check the ChatGPT installation.");
    }
    let home = muster_agent::codex::home().ok_or_else(|| io::Error::other("Missing Codex home"))?;
    let dir = home.join("muster-desktop");
    if let Ok(bytes) = fs::read(dir.join("last-launch.json"))
        && let Ok(issue) = serde_json::from_slice::<Option<IpcIssue>>(&bytes)
    {
        match issue {
            Some(IpcIssue::NativeDesktop) => {
                println!("Last launch: {}", IpcIssue::NativeDesktop.reason())
            }
            Some(issue) => println!("Last launch used desktop stdio. {}", issue.reason()),
            None => println!("Last launch passed the IPC check."),
        }
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (kind, socket) = rt.block_on(muster_agent::codex_writer::endpoint(&home));
    println!("Checking {kind} IPC only. This does not verify ChatGPT Remote.");
    match rt.block_on(probe(&socket, signed)) {
        Ok(()) => println!("Live desktop IPC ready. Thread eligibility is checked on send."),
        Err(issue) => println!("Live desktop IPC unavailable. {}", issue.reason()),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn launch_record_contains_only_the_last_diagnostic() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("last-launch.json");
        record(dir.path(), Some(IpcIssue::Protocol)).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), r#""Protocol""#);
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o077, 0);
        record(dir.path(), None).unwrap();
        assert_eq!(fs::read_to_string(file).unwrap(), "null");
    }
}
