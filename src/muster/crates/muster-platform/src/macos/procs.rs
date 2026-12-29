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
/// name is `name` (the desk's Flowbar guard, ADR 0017).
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
    each_path(|pid, path| visit(pid, &String::from_utf8_lossy(path)));
}

/// Enumerate once per discovery pass. No pid or path outlives the pass.
pub(super) fn matching_processes(
    suffixes: &[Option<&str>],
    relay: Option<&Path>,
) -> (Vec<Vec<u32>>, Vec<Row>) {
    let mut rows = Vec::new();
    let mut groups = vec![Vec::new(); suffixes.len()];
    each_process(|pid, path| {
        // Only the app bundle and the optional relay can participate
        // in the signed worker ancestry checked by desktop_codex_workers.
        if (chatgpt_contents(path).is_some() || relay == Some(Path::new(path)))
            && let Ok(Some((_, parent))) = super::codesign::process_info(pid)
        {
            rows.push((pid, parent, path.to_owned()));
        }
        for (suffix, group) in suffixes.iter().zip(&mut groups) {
            if suffix.is_some_and(|s| path.ends_with(s)) {
                group.push(pid);
            }
        }
    });
    (groups, rows)
}

/// Use the path already returned by libproc. As in executable(), reject
/// truncated paths and malformed UTF-8 before looking up a bundle.
pub(super) fn running_bundles() -> std::collections::BTreeSet<std::path::PathBuf> {
    let mut bundles = std::collections::BTreeSet::new();
    each_path(|_, bytes| {
        if bytes.len() < libc::PROC_PIDPATHINFO_MAXSIZE as usize
            && let Ok(path) = std::str::from_utf8(bytes)
            && let Some(bundle) = bundle_for_executable(Path::new(path))
            && !bundles.contains(bundle)
        {
            bundles.insert(bundle.to_path_buf());
        }
    });
    bundles
}

fn each_path(mut visit: impl FnMut(u32, &[u8])) {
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
        visit(pid as u32, &path[..len as usize]);
    }
}

/// Between inventories, ask the kernel only about children of the known
/// desktop launch. The PID list itself grants no authority. Rebuild the
/// parent/path evidence and run the same signed-ancestry check every time.
pub async fn runtime_files(
    roots: &[u32],
) -> Vec<(
    muster_agent::controller::ProcessIdentity,
    std::path::PathBuf,
)> {
    let relay = own_relay();
    let rows = worker_tree(roots, relay.as_deref())
        .unwrap_or_else(|| matching_processes(&[], relay.as_deref()).1);
    codex_runtime_files(&rows, relay.as_deref()).await
}

fn children(parent: u32) -> Option<Vec<u32>> {
    // sys/proc_info.h. proc_listpids returns bytes, unlike proc_listallpids.
    const PROC_PPID_ONLY: u32 = 6;
    let mut pids = vec![0u32; 64];
    loop {
        let bytes = std::mem::size_of_val(&pids[..]);
        // SAFETY: pids is writable for bytes, and the kernel writes pid_t values.
        let n = unsafe {
            libc::proc_listpids(
                PROC_PPID_ONLY,
                parent,
                pids.as_mut_ptr().cast(),
                bytes as i32,
            )
        };
        if n < 0 || n as usize % std::mem::size_of::<u32>() != 0 {
            return None;
        }
        if (n as usize) < bytes {
            pids.truncate(n as usize / std::mem::size_of::<u32>());
            return Some(pids);
        }
        if pids.len() >= 4096 {
            return None;
        }
        pids.resize(pids.len() * 2, 0);
    }
}

fn worker_tree(roots: &[u32], relay: Option<&Path>) -> Option<Vec<Row>> {
    let mut pending = roots.iter().map(|&pid| (pid, 0)).collect::<Vec<_>>();
    let mut seen = std::collections::HashSet::new();
    let mut rows = Vec::new();
    while let Some((pid, depth)) = pending.pop() {
        if pid == 0 || !seen.insert(pid) {
            continue;
        }
        if seen.len() > 1024 {
            return None;
        }
        let Some(path) = executable(pid) else {
            continue;
        };
        let path = path.to_str()?;
        if depth == 0 {
            if !path.ends_with("/ChatGPT.app/Contents/MacOS/ChatGPT") {
                continue;
            }
        } else if chatgpt_contents(path).is_none() && relay != Some(Path::new(path)) {
            continue;
        }
        let Some((_, parent)) = super::codesign::process_info(pid).ok()? else {
            continue;
        };
        rows.push((pid, parent, path.to_owned()));
        if depth <= MAX_LAUNCHERS && !path.ends_with("/codex") {
            pending.extend(children(pid)?.into_iter().map(|child| (child, depth + 1)));
        }
    }
    Some(rows)
}

/// Observe files held by the signed Codex desktop's own worker. This does not
/// invoke a provider CLI or confer an Accessibility controller.
pub(super) async fn codex_runtime_files(
    rows: &[Row],
    relay: Option<&Path>,
) -> Vec<(
    muster_agent::controller::ProcessIdentity,
    std::path::PathBuf,
)> {
    use super::codesign;
    use muster_agent::controller::ProcessIdentity;
    use std::time::Duration;
    let app = muster_core::apps::CODEX.requirement();
    let team = format!(
        "anchor apple generic and certificate leaf[subject.OU] = \"{}\"",
        muster_core::apps::CODEX.team_id
    );
    let workers: Vec<_> = desktop_codex_workers(rows, relay, |pid, signer| {
        codesign::discovery_process_satisfies(
            pid,
            match signer {
                Signer::App => &app,
                Signer::Team => &team,
            },
        )
    })
    .into_iter()
    .filter_map(|pid| codesign::process_start(pid).map(|start| ProcessIdentity { pid, start }))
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
    // The same rollout can be open on two descriptors.
    files.sort_by(|(a, x), (b, y)| (a.pid, x).cmp(&(b.pid, y)));
    files.dedup();
    files
}

/// A process: its pid, its parent's pid and the executable file it runs,
/// as the kernel reports them. `ps -o comm` is not used: it shows the
/// launch's `argv[0]`, which can be relative or any text.
pub(super) type Row = (u32, u32, String);

/// Whose signature a process on a Codex worker's line of launch must carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Signer {
    /// The ChatGPT app itself: `CODEX.requirement()`.
    App,
    /// The app's developer, as its helpers and its bundled Codex CLI are.
    Team,
}

/// The most processes that may stand between the ChatGPT app's main
/// process and its Codex worker. ChatGPT 26.1212 starts `codex app-server`
/// from the helper that runs its Node service (`Codex (Aperitif)`), and
/// Muster's opt-in relay (ADR 0005) stands between that helper and the
/// worker it starts.
const MAX_LAUNCHERS: usize = 3;

const CHATGPT_CONTENTS: &str = "/ChatGPT.app/Contents/";

/// `…/ChatGPT.app/Contents/` of an executable inside a ChatGPT app bundle.
fn chatgpt_contents(path: &str) -> Option<&str> {
    path.find(CHATGPT_CONTENTS)
        .map(|at| &path[..at + CHATGPT_CONTENTS.len()])
}

/// The ChatGPT app's own Codex workers among `rows`, by pid: a `codex` of an
/// app bundle whose line of launch reaches that bundle's signed main process
/// through at most [`MAX_LAUNCHERS`] processes, each of them that bundle's
/// own signed code other than a `codex`, or Muster's `relay`. A `codex`
/// that Muster started, that runs in a terminal, under `sshd` or as a
/// daemon of its own, or that a worker or a shell started has another
/// process on that line and is not one. Signatures are asked for only on a
/// line that reaches the app; codesign alone cannot tell these apart, as
/// they all run the same signed CLI.
fn desktop_codex_workers(
    rows: &[Row],
    relay: Option<&Path>,
    signed: impl Fn(u32, Signer) -> bool,
) -> Vec<u32> {
    let table: std::collections::HashMap<u32, (u32, &str)> = rows
        .iter()
        .map(|(pid, parent, path)| (*pid, (*parent, path.as_str())))
        .collect();
    let launched_by_app = |pid: u32, parent: u32, contents: &str| {
        let mut launchers = Vec::new();
        let mut at = parent;
        for _ in 0..=MAX_LAUNCHERS {
            if at <= 1 || at == pid {
                return false;
            }
            let Some(&(up, exe)) = table.get(&at) else {
                return false;
            };
            match exe.strip_prefix(contents) {
                Some("MacOS/ChatGPT") => {
                    return signed(at, Signer::App)
                        && launchers.iter().all(|l| signed(*l, Signer::Team))
                        && signed(pid, Signer::Team);
                }
                Some(own) if !own.ends_with("/codex") => launchers.push(at),
                _ if relay.is_some_and(|relay| Path::new(exe) == relay) => {}
                _ => return false,
            }
            at = up;
        }
        false
    };
    let mut workers: Vec<u32> = rows
        .iter()
        .filter(|(pid, parent, path)| {
            path.ends_with("/codex")
                && chatgpt_contents(path)
                    .is_some_and(|contents| launched_by_app(*pid, *parent, contents))
        })
        .map(|(pid, ..)| *pid)
        .collect();
    workers.sort_unstable();
    workers.dedup();
    workers
}

/// Muster's opt-in desktop relay (ADR 0005) in this daemon's own bundle.
/// It is known by the file it runs, which only Muster's installer writes.
pub(super) fn own_relay() -> Option<std::path::PathBuf> {
    let exe = executable(std::process::id())?;
    Some(bundle_for_executable(&exe)?.join("Contents/Helpers/muster-codex-desktop"))
}

/// The processes other than this one that have any of `files` open, as
/// `lsof` finds them by device and inode (ADR 0005). Only files that exist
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
        let Some(mut registration) = muster_agent::claude_runtime::parse(&bytes, pid) else {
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
        // Only an idle interactive worker could be offered End process
        // (ADR 0008); its children are read for nothing else.
        if state == ProcessState::Running
            && registration.idle_since().is_some()
            && registration.own_interactive()
        {
            registration.quiet_children = super::terminate::worker_children_quiet(pid);
        }
        out.push((registration, state));
    }
    out
}

/// The bundle owning this live executable, not the default URL-scheme handler.
pub fn process_bundle(pid: u32) -> Option<std::path::PathBuf> {
    bundle_for_executable(&executable(pid)?).map(Path::to_path_buf)
}

/// The executable file a live process runs, as the kernel knows it. `None`
/// when the pid is gone, and also when the file the process was started
/// from has since been deleted or replaced.
pub fn executable(pid: u32) -> Option<std::path::PathBuf> {
    let mut path = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: writable buffer of the advertised length, initialized by libproc.
    let len =
        unsafe { libc::proc_pidpath(pid as i32, path.as_mut_ptr().cast(), path.len() as u32) };
    if len <= 0 || len as usize >= path.len() {
        return None;
    }
    let path = std::str::from_utf8(&path[..len as usize]).ok()?;
    Some(std::path::PathBuf::from(path))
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
    /// (ADR 0017): this test binary finds itself, and a name no process has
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
    fn scoped_process_listing_finds_this_child_and_rejects_unrelated_roots() {
        let pid = std::process::id();
        let (_, parent) = super::super::codesign::process_info(pid).unwrap().unwrap();
        assert!(children(parent).unwrap().contains(&pid));
        assert!(worker_tree(&[pid, pid], None).unwrap().is_empty());
        assert!(worker_tree(&[], None).unwrap().is_empty());
    }

    #[test]
    #[ignore = "Requires a running desktop application; inspects process metadata only"]
    fn live_scoped_worker_tree_matches_the_complete_snapshot() {
        let relay = own_relay();
        let full = || {
            matching_processes(
                &[Some("ChatGPT.app/Contents/MacOS/ChatGPT")],
                relay.as_deref(),
            )
        };
        let (roots, rows) = full();
        assert!(!roots[0].is_empty());
        let scoped = || worker_tree(&roots[0], relay.as_deref()).unwrap();
        let workers = |rows: &[Row]| desktop_codex_workers(rows, relay.as_deref(), |_, _| true);
        let expected = workers(&rows);
        assert_eq!(workers(&scoped()), expected);
        let start = std::time::Instant::now();
        for _ in 0..15 {
            assert_eq!(workers(&full().1), expected);
        }
        let previous = start.elapsed();
        let start = std::time::Instant::now();
        for _ in 0..15 {
            assert_eq!(workers(&scoped()), expected);
        }
        eprintln!(
            "workers={} full={previous:?} scoped={:?}",
            expected.len(),
            start.elapsed()
        );
    }

    #[test]
    fn batched_discovery_preserves_overlaps_and_disabled_profiles() {
        let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
        let (groups, _) = matching_processes(
            &[
                Some(exe.to_str().unwrap()),
                None,
                Some(exe.file_name().unwrap().to_str().unwrap()),
            ],
            None,
        );
        assert!(groups[0].contains(&std::process::id()));
        assert!(groups[1].is_empty());
        assert!(groups[2].contains(&std::process::id()));
    }

    #[test]
    fn finds_this_process_by_its_exact_executable() {
        let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
        assert!(pids_by_executable(&exe).contains(&std::process::id()));
        let elsewhere = Path::new("/nonexistent").join(exe.strip_prefix("/").unwrap());
        assert!(!pids_by_executable(&elsewhere).contains(&std::process::id()));
    }

    /// ADR 0005: a thread is held while another process keeps its lock or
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

#[cfg(test)]
mod codex_worker_tests {
    use super::*;
    use std::cell::RefCell;

    const APP: &str = "/Applications/ChatGPT.app/Contents/MacOS/ChatGPT";
    const HELPER: &str = "/Applications/ChatGPT.app/Contents/Frameworks/Codex Framework.framework/Versions/A/Helpers/Codex (Aperitif).app/Contents/MacOS/Codex (Aperitif)";
    const CLI: &str =
        "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex";
    const RELAY: &str = "/Applications/Muster.app/Contents/Helpers/muster-codex-desktop";
    const ALL_SIGNED: fn(u32, Signer) -> bool = |_, _| true;

    fn rows(rows: &[(u32, u32, &str)]) -> Vec<Row> {
        rows.iter()
            .map(|(pid, parent, path)| (*pid, *parent, path.to_string()))
            .collect()
    }

    /// The layout of ChatGPT 26.1212 with its bundled Codex CLI, next to
    /// the other `codex` processes a Mac can run.
    fn mac() -> Vec<Row> {
        rows(&[
            (100, 1, APP),
            // The helper that runs the app's Node service.
            (110, 100, HELPER),
            // `codex app-server`: holds the threads' writer locks and rollouts.
            (120, 110, CLI),
            (
                121,
                120,
                "/Applications/ChatGPT.app/Contents/Resources/codex-cli/bin/codex-code-mode-host",
            ),
            // `codex exec-server`, which the main process starts itself.
            (130, 100, CLI),
            // Muster's own `codex app-server --listen stdio://`.
            (200, 1, "/Applications/Muster.app/Contents/MacOS/musterd"),
            (201, 200, CLI),
            // A `codex app-server` daemon of its own.
            (300, 1, CLI),
            // `codex app-server proxy` for a desktop on another Mac.
            (400, 1, "/usr/libexec/sshd-session"),
            (401, 400, "/usr/libexec/sshd-session"),
            (402, 401, CLI),
            // The CLI in a terminal.
            (
                500,
                1,
                "/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal",
            ),
            (501, 500, "/usr/bin/login"),
            (502, 501, "/bin/zsh"),
            (503, 502, CLI),
            // A command of a turn, and a `codex` the worker itself started.
            (600, 120, "/bin/zsh"),
            (601, 600, CLI),
            (602, 120, CLI),
            (603, 121, CLI),
        ])
    }

    /// The app starts its app-server from a helper, not from its main
    /// process, and its exec-server from the main process.
    #[test]
    fn finds_the_apps_workers_under_its_helper() {
        assert_eq!(
            desktop_codex_workers(&mac(), None, ALL_SIGNED),
            vec![120, 130]
        );
    }

    /// Muster's own child, a daemon of its own, the SSH proxy, a CLI in a
    /// terminal or a shell and one a worker started are not the app's, and
    /// are not even asked for a signature.
    #[test]
    fn a_codex_the_app_did_not_start_is_not_its_worker() {
        let asked = RefCell::new(Vec::new());
        let found = desktop_codex_workers(&mac(), None, |pid, signer| {
            asked.borrow_mut().push((pid, signer));
            true
        });
        assert_eq!(found, vec![120, 130]);
        let asked = asked.into_inner();
        for pid in [
            200, 201, 300, 400, 401, 402, 500, 502, 503, 600, 601, 602, 603,
        ] {
            assert!(asked.iter().all(|(p, _)| *p != pid), "{pid} was asked");
        }
        let mut asked = asked;
        asked.sort_unstable_by_key(|(pid, _)| *pid);
        asked.dedup();
        assert_eq!(
            asked,
            vec![
                (100, Signer::App),
                (110, Signer::Team),
                (120, Signer::Team),
                (130, Signer::Team),
            ]
        );
    }

    /// Each process on the line must carry its signature: the app's own on
    /// the main process, the developer's on the helper and the worker.
    #[test]
    fn every_process_on_the_line_is_signed() {
        for (unsigned, expected) in [
            ((100, Signer::App), Vec::<u32>::new()),
            ((110, Signer::Team), vec![130]),
            ((120, Signer::Team), vec![130]),
            ((130, Signer::Team), vec![120]),
            // The main process is asked for the app's signature only.
            ((100, Signer::Team), vec![120, 130]),
        ] {
            let found =
                desktop_codex_workers(&mac(), None, |pid, signer| (pid, signer) != unsigned);
            assert_eq!(found, expected, "{unsigned:?}");
        }
    }

    /// With the relay of ADR 0005 the worker is the relay's child; only the
    /// relay in Muster's own bundle stands in between, and it needs no
    /// ChatGPT signature.
    #[test]
    fn the_relay_may_stand_between_the_helper_and_the_worker() {
        let mac = rows(&[
            (100, 1, APP),
            (110, 100, HELPER),
            (700, 110, RELAY),
            (701, 700, CLI),
        ]);
        let asked = RefCell::new(Vec::new());
        let found = desktop_codex_workers(&mac, Some(Path::new(RELAY)), |pid, signer| {
            asked.borrow_mut().push((pid, signer));
            true
        });
        assert_eq!(found, vec![701]);
        assert!(asked.into_inner().iter().all(|(pid, _)| *pid != 700));
        assert!(desktop_codex_workers(&mac, None, ALL_SIGNED).is_empty());
        let elsewhere = Path::new("/tmp/Muster.app/Contents/Helpers/muster-codex-desktop");
        assert!(desktop_codex_workers(&mac, Some(elsewhere), ALL_SIGNED).is_empty());
        // Both the helper and the worker still need their signatures.
        for unsigned in [110, 701] {
            assert!(
                desktop_codex_workers(&mac, Some(Path::new(RELAY)), |pid, _| pid != unsigned)
                    .is_empty()
            );
        }
    }

    /// A line longer than [`MAX_LAUNCHERS`], one that loops, and a worker of
    /// another ChatGPT bundle than the main process's are not the app's.
    #[test]
    fn the_line_is_short_and_stays_in_one_bundle() {
        let line = |helpers: u32| {
            let mut mac = rows(&[(100, 1, APP)]);
            for helper in 0..helpers {
                mac.push((101 + helper, 100 + helper, HELPER.to_string()));
            }
            mac.push((200, 100 + helpers, CLI.to_string()));
            mac
        };
        assert_eq!(
            desktop_codex_workers(&line(MAX_LAUNCHERS as u32), None, ALL_SIGNED),
            vec![200]
        );
        assert!(
            desktop_codex_workers(&line(MAX_LAUNCHERS as u32 + 1), None, ALL_SIGNED).is_empty()
        );
        let looped = rows(&[(300, 301, HELPER), (301, 300, HELPER), (302, 301, CLI)]);
        assert!(desktop_codex_workers(&looped, None, ALL_SIGNED).is_empty());
        let own_parent = rows(&[(400, 400, CLI)]);
        assert!(desktop_codex_workers(&own_parent, None, ALL_SIGNED).is_empty());
        let orphan = rows(&[(500, 499, CLI)]);
        assert!(desktop_codex_workers(&orphan, None, ALL_SIGNED).is_empty());
        let other = rows(&[
            (100, 1, APP),
            (101, 100, HELPER),
            (
                102,
                101,
                "/Users/example/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex",
            ),
        ]);
        assert!(desktop_codex_workers(&other, None, ALL_SIGNED).is_empty());
    }

    /// The rows come from the kernel: this test process is listed with its
    /// parent and the file it runs.
    #[test]
    fn lists_this_process_with_its_parent_and_executable() {
        let me = std::process::id();
        let exe = std::env::current_exe().unwrap().canonicalize().unwrap();
        let parent = std::os::unix::process::parent_id();
        assert!(
            matching_processes(&[], Some(&exe))
                .1
                .iter()
                .any(|(pid, up, path)| *pid == me && *up == parent && Path::new(path) == exe)
        );
        assert_eq!(executable(me), Some(exe));
    }

    /// A process whose executable was deleted after it started has none:
    /// a stale daemon left behind by an upgrade looks like this.
    #[test]
    fn a_deleted_executable_is_gone() {
        let dir = std::env::temp_dir().join(format!("muster-exe-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("sleep");
        std::fs::copy("/bin/sleep", &copy).unwrap();
        // Only this test's own child runs from the copy.
        let mut child = std::process::Command::new(&copy).arg("30").spawn().unwrap();
        let pid = child.id();
        assert_eq!(executable(pid), Some(copy.canonicalize().unwrap()));
        std::fs::remove_file(&copy).unwrap();
        assert_eq!(executable(pid), None);
        assert!(super::super::codesign::process_start(pid).is_some());
        child.kill().unwrap();
        child.wait().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
