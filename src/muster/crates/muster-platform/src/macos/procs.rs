//! Running processes by executable path, through libproc. `pgrep` does not
//! see every GUI process here (the Claude desktop app's main process among
//! them), so the bridge asks the kernel directly.

use std::path::Path;

/// Pids whose executable path ends with `suffix` (e.g.
/// `Claude.app/Contents/MacOS/Claude`).
pub fn pids_by_executable_suffix(suffix: &str) -> Vec<u32> {
    pids_where(|path| path.ends_with(suffix))
}

/// Pids running exactly the executable at `path`.
pub fn pids_by_executable(path: &Path) -> Vec<u32> {
    pids_where(|running| Path::new(running) == path)
}

/// The executable paths of the running processes whose executable's file
/// name is `name` (the desk's Flowbar guard, ADR 0429).
pub fn executables_named(name: &str) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    each_process(|_, path| {
        let path = Path::new(path);
        if path.file_name().is_some_and(|file| file == name) {
            out.push(path.to_path_buf());
        }
    });
    out
}

fn pids_where(matches: impl Fn(&str) -> bool) -> Vec<u32> {
    let mut out = Vec::new();
    each_process(|pid, path| {
        if matches(path) {
            out.push(pid);
        }
    });
    out
}

/// Calls `visit` with the pid and executable path of every process this
/// user may inspect.
fn each_process(mut visit: impl FnMut(u32, &str)) {
    // SAFETY: a null buffer asks for the size only.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return;
    }
    let mut pids = vec![0i32; count as usize + 64];
    let bytes = (pids.len() * std::mem::size_of::<i32>()) as i32;
    // SAFETY: the buffer is valid for `bytes` bytes.
    let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    if got <= 0 {
        return;
    }
    let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    for &pid in &pids[..got as usize] {
        if pid <= 0 {
            continue;
        }
        // SAFETY: the buffer is valid for its length; the call writes a NUL-terminated path.
        let len = unsafe { libc::proc_pidpath(pid, path.as_mut_ptr().cast(), path.len() as u32) };
        if len <= 0 {
            continue;
        }
        let text = String::from_utf8_lossy(&path[..len as usize]);
        visit(pid as u32, text.as_ref());
    }
}

/// Observe files held by the signed Codex desktop's own worker. This does not
/// invoke a provider CLI or confer an Accessibility controller.
pub async fn codex_runtime_files() -> Vec<(
    muster_agent::controller::ProcessIdentity,
    std::path::PathBuf,
)> {
    use super::codesign;
    use muster_agent::controller::ProcessIdentity;
    use std::time::Duration;
    let output = match tokio::time::timeout(
        Duration::from_secs(2),
        tokio::process::Command::new("/bin/ps")
            .args(["-axo", "pid=,ppid=,comm="])
            .kill_on_drop(true)
            .output(),
    )
    .await
    {
        Ok(Ok(o)) if o.status.success() => o,
        _ => return Vec::new(),
    };
    let mut rows = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let mut fields = line.trim().splitn(2, char::is_whitespace);
        let Some(pid) = fields.next().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        let Some(rest) = fields.next() else { continue };
        let mut fields = rest.trim().splitn(2, char::is_whitespace);
        let Some(parent) = fields.next().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        rows.push((pid, parent, fields.next().unwrap_or("").trim().to_string()));
    }
    let roots: Vec<_> = rows
        .iter()
        .filter(|(pid, _, path)| {
            path.ends_with("ChatGPT.app/Contents/MacOS/ChatGPT")
                && codesign::discovery_process_satisfies(
                    *pid,
                    &muster_core::apps::CODEX.requirement(),
                )
        })
        .map(|(pid, _, _)| *pid)
        .collect();
    let workers: Vec<_> = rows
        .iter()
        .filter(|(pid, parent, path)| {
            roots.contains(parent)
                && path.contains("/ChatGPT.app/Contents/")
                && path.ends_with("/codex")
                && codesign::discovery_process_satisfies(
                    *pid,
                    &format!(
                        "anchor apple generic and certificate leaf[subject.OU] = \"{}\"",
                        muster_core::apps::CODEX.team_id
                    ),
                )
        })
        .filter_map(|(pid, _, _)| {
            codesign::process_start(*pid).map(|start| ProcessIdentity { pid: *pid, start })
        })
        .collect();
    if workers.is_empty() {
        return Vec::new();
    }
    let pids = workers
        .iter()
        .map(|p| p.pid.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let output = match tokio::time::timeout(
        Duration::from_secs(2),
        tokio::process::Command::new("/usr/sbin/lsof")
            .args(["-n", "-P", "-a", "-p", &pids, "-Fpn"])
            .kill_on_drop(true)
            .output(),
    )
    .await
    {
        Ok(Ok(o)) => o,
        _ => return Vec::new(),
    };
    let live: Vec<_> = workers
        .into_iter()
        .filter(|p| codesign::process_start(p.pid) == Some(p.start))
        .collect();
    let mut process = None;
    let mut files = Vec::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        if let Some(pid) = line.strip_prefix('p').and_then(|s| s.parse::<u32>().ok()) {
            process = live.iter().find(|p| p.pid == pid).copied();
        } else if let Some(path) = line.strip_prefix('n') {
            if let Some(identity) = process
                && path.ends_with(".jsonl")
            {
                files.push((identity, std::path::PathBuf::from(path)));
            }
        }
    }
    files
}

/// The processes other than this one that have any of `files` open, as
/// `lsof` finds them by device and inode (ADR 0515). Only files that exist
/// are asked about: `lsof` refuses the whole request over a missing one, and
/// a file can go between the check and the call, so a refused request is
/// asked once more. `Holders::Unknown` when `lsof` cannot answer.
pub async fn holders(files: &[std::path::PathBuf]) -> muster_agent::route::Holders {
    use muster_agent::route::Holders;
    for _ in 0..2 {
        let present: Vec<_> = files.iter().filter(|f| f.exists()).collect();
        if present.is_empty() {
            return Holders::Processes(Vec::new());
        }
        let output = match tokio::time::timeout(
            std::time::Duration::from_secs(3),
            tokio::process::Command::new("/usr/sbin/lsof")
                .args(["-n", "-P", "-w", "-F", "p", "--"])
                .args(&present)
                .kill_on_drop(true)
                .output(),
        )
        .await
        {
            Ok(Ok(output)) => output,
            _ => return Holders::Unknown,
        };
        match lsof_holders(&output.stdout, &output.stderr, output.status.code()) {
            Some(pids) => {
                let me = std::process::id();
                return Holders::Processes(pids.into_iter().filter(|pid| *pid != me).collect());
            }
            None => continue,
        }
    }
    Holders::Unknown
}

/// The pids of `lsof -F p` output. `lsof` exits 0 when every named file is
/// open somewhere and 1 when some are not, still listing the processes
/// that have the others open; with no file open at all it prints nothing.
/// A message on standard error, such as a file it could not find, a line
/// that is not a process or descriptor, or any other exit is not an answer.
fn lsof_holders(stdout: &[u8], stderr: &[u8], code: Option<i32>) -> Option<Vec<u32>> {
    let text = std::str::from_utf8(stdout).ok()?;
    if !matches!(code, Some(0 | 1)) || !stderr.is_empty() {
        return None;
    }
    let mut pids = Vec::new();
    for line in text.lines() {
        match line.split_at_checked(1)? {
            ("p", pid) => pids.push(pid.parse().ok()?),
            ("f", _) => {}
            _ => return None,
        }
    }
    if code == Some(0) && pids.is_empty() {
        return None;
    }
    pids.sort_unstable();
    pids.dedup();
    Some(pids)
}

/// Read Claude's per-worker registration and validate the actual launch and signer.
/// The signed GUI remaining alive is not evidence that a session worker exists.
pub fn claude_runtime_sessions() -> Vec<(
    muster_agent::claude_runtime::Registration,
    muster_agent::controller::ProcessState,
)> {
    use muster_agent::controller::ProcessState;
    let Some(home) = std::env::var_os("HOME") else {
        return Vec::new();
    };
    let root = std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::PathBuf::from(home).join(".claude"))
        .join("sessions");
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten().take(4096) {
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Some(pid) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.parse::<u32>().ok())
        else {
            continue;
        };
        if !entry
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= 65536)
        {
            continue;
        }
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let Some(registration) = muster_agent::claude_runtime::parse(&bytes, pid) else {
            continue;
        };
        let state = match super::codesign::observe_process_start(pid) {
            Ok(Some(start)) if start / 1_000_000 == registration.process.start / 1_000_000 => {
                if !super::codesign::discovery_process_satisfies(
                    pid,
                    crate::requirements::CLAUDE_CLI,
                ) {
                    continue;
                }
                ProcessState::Running
            }
            Ok(_) => ProcessState::Ended,
            Err(_) => ProcessState::Unknown,
        };
        out.push((registration, state));
    }
    out
}

/// The bundle owning this live executable, not the default URL-scheme handler.
pub fn process_bundle(pid: u32) -> Option<std::path::PathBuf> {
    let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: writable buffer of the advertised length, initialized by libproc.
    let len =
        unsafe { libc::proc_pidpath(pid as i32, path.as_mut_ptr().cast(), path.len() as u32) };
    if len <= 0 || len as usize >= path.len() {
        return None;
    }
    let path = std::str::from_utf8(&path[..len as usize]).ok()?;
    bundle_for_executable(Path::new(path)).map(Path::to_path_buf)
}

/// The app bundle an executable in its `Contents/MacOS` belongs to.
pub fn bundle_for_executable(path: &Path) -> Option<&Path> {
    if !path.is_absolute() {
        return None;
    }
    let macos = path.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && bundle.extension()? == "app")
        .then_some(bundle)
}

#[cfg(test)]
mod bundle_tests {
    use super::*;

    /// The Flowbar guard lists processes by their executable's file name
    /// (ADR 0429): this test binary finds itself, and a name no process has
    /// finds nothing.
    #[test]
    fn lists_executables_by_file_name() {
        let exe = std::env::current_exe().unwrap();
        let name = exe.file_name().unwrap().to_str().unwrap();
        assert!(
            executables_named(name)
                .iter()
                .all(|path| path.file_name() == exe.file_name())
        );
        assert!(!executables_named(name).is_empty());
        assert!(executables_named("no-process-is-named-this").is_empty());
    }

    #[test]
    fn finds_this_process_by_its_exact_executable() {
        let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
        assert!(pids_by_executable(&exe).contains(&std::process::id()));
        let elsewhere = Path::new("/nonexistent").join(exe.strip_prefix("/").unwrap());
        assert!(!pids_by_executable(&elsewhere).contains(&std::process::id()));
    }

    /// ADR 0515: a thread is held while another process keeps its lock or
    /// rollout open; this daemon's own handles do not count, and a file
    /// that does not exist is held by nobody.
    #[tokio::test]
    async fn names_the_other_processes_that_hold_a_file_open() {
        use muster_agent::route::Holders;
        let dir = std::env::temp_dir().join(format!("muster-holders-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (lock, rollout) = (dir.join("t.lock"), dir.join("t.jsonl"));
        std::fs::write(&lock, b"").unwrap();
        std::fs::write(&rollout, b"{}\n").unwrap();
        let missing = dir.join("gone.jsonl");
        let files = [lock.clone(), rollout.clone(), missing.clone()];
        let _own = std::fs::File::open(&rollout).unwrap();
        assert_eq!(holders(&files).await, Holders::Processes(Vec::new()));
        let mut writer = std::process::Command::new("/bin/sleep")
            .arg("30")
            .stdin(std::fs::File::open(&lock).unwrap())
            .spawn()
            .unwrap();
        assert_eq!(holders(&files).await, Holders::Processes(vec![writer.id()]));
        assert_eq!(
            holders(std::slice::from_ref(&missing)).await,
            Holders::Processes(Vec::new())
        );
        writer.kill().unwrap();
        writer.wait().unwrap();
        assert_eq!(holders(&files).await, Holders::Processes(Vec::new()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reads_lsof_answers_and_refuses_anything_else() {
        assert_eq!(
            lsof_holders(b"p12\nf3\np7\nf4\np12\nf5\n", b"", Some(0)),
            Some(vec![7, 12])
        );
        // Some of the files are open, or none.
        assert_eq!(lsof_holders(b"p12\nf3\n", b"", Some(1)), Some(vec![12]));
        assert_eq!(lsof_holders(b"", b"", Some(1)), Some(Vec::new()));
        // A refused request (a file that went away) or a crash is no answer.
        assert_eq!(
            lsof_holders(b"", b"lsof: status error on /x: No such file", Some(1)),
            None
        );
        assert_eq!(lsof_holders(b"p12\n", b"lsof: warning", Some(0)), None);
        assert_eq!(lsof_holders(b"", b"", Some(0)), None);
        assert_eq!(lsof_holders(b"", b"", None), None);
        assert_eq!(lsof_holders(b"p1\n", b"", Some(2)), None);
        assert_eq!(lsof_holders(b"pX\n", b"", Some(0)), None);
        assert_eq!(lsof_holders(b"p1\nn/x\n", b"", Some(0)), None);
    }

    #[test]
    fn targets_only_the_observed_application_bundle() {
        assert_eq!(
            bundle_for_executable(Path::new(
                "/Applications/Example App.app/Contents/MacOS/Example"
            )),
            Some(Path::new("/Applications/Example App.app"))
        );
        for path in [
            "/usr/bin/true",
            "Example.app/Contents/MacOS/Example",
            "/Applications/Example.app/Contents/Helpers/worker",
            "/tmp/Contents/MacOS/main",
        ] {
            assert!(bundle_for_executable(Path::new(path)).is_none());
        }
    }
}
