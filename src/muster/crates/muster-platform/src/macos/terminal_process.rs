//! Which Orca terminal pane a Codex or Claude Code CLI runs in, read from
//! the CLI process itself (ADR 0011). Orca starts every terminal with
//! `ORCA_PANE_KEY`, `ORCA_WORKTREE_ID` and `ORCA_AGENT_HOOK_ENDPOINT` in
//! its environment, and a CLI started there inherits them. Facts only:
//! `muster_agent::orca_ide::live` decides whether a prompt is sent.
//!
//! Everything here reads processes of the current user and opens nothing
//! of theirs: the environment through `KERN_PROCARGS2`, open files through
//! `proc_pidfdinfo`, and the terminal's foreground group through
//! `PROC_PIDTBSDINFO`.
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::{Path, PathBuf};

use muster_agent::orca_ide::live::PaneProcess;

/// The environment variables of a process Orca started in a terminal.
const PANE_KEY: &str = "ORCA_PANE_KEY";
const WORKTREE_ID: &str = "ORCA_WORKTREE_ID";
const HOOK_ENDPOINT: &str = "ORCA_AGENT_HOOK_ENDPOINT";

/// `PROC_PIDFDVNODEPATHINFO`, absent from libc.
const PROC_PIDFDVNODEPATHINFO: i32 = 2;
/// `sizeof(struct proc_fileinfo)` and `sizeof(struct vnode_info)`: the
/// path of a `vnode_fdinfowithpath` follows them.
const FILEINFO: usize = 24;
const VNODE_INFO: usize = 152;
const MAXPATHLEN: usize = 1024;
const VNODE_PATH_INFO: usize = FILEINFO + VNODE_INFO + MAXPATHLEN;
/// `e_tdev` of a process without a controlling terminal (`NODEV`).
const NODEV: u32 = u32::MAX;

/// What `PROC_PIDTBSDINFO` says about one process.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bsd {
    uid: u32,
    pgid: u32,
    tdev: u32,
    tpgid: u32,
    /// Start time in microseconds, the unit of `codesign::process_start`.
    start: u64,
}

fn bsd(pid: u32) -> Option<Bsd> {
    let mut info = std::mem::MaybeUninit::<libc::proc_bsdinfo>::zeroed();
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: the buffer is sized for the struct the flavor fills.
    let n = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDTBSDINFO,
            0,
            info.as_mut_ptr() as *mut c_void,
            size,
        )
    };
    if n != size {
        return None;
    }
    // SAFETY: the kernel filled the whole struct.
    let info = unsafe { info.assume_init() };
    Some(Bsd {
        uid: info.pbi_uid,
        pgid: info.pbi_pgid,
        tdev: info.e_tdev,
        tpgid: info.e_tpgid,
        start: info.pbi_start_tvsec * 1_000_000 + info.pbi_start_tvusec,
    })
}

/// The environment of `pid`, which must belong to this user. `None` when
/// the kernel does not give it.
pub fn environment(pid: u32) -> Option<HashMap<String, String>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as i32];
    let mut size: libc::size_t = 0;
    // SAFETY: a null buffer asks for the size only.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 || !(4..=4 << 20).contains(&size) {
        return None;
    }
    let mut buffer = vec![0u8; size];
    // SAFETY: the buffer is valid for `size` bytes.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    parse_procargs(&buffer[..size.min(buffer.len())])
}

/// `KERN_PROCARGS2`: argc, the executable path, padding NULs, argc
/// arguments, then `NAME=value` strings until an empty one.
fn parse_procargs(bytes: &[u8]) -> Option<HashMap<String, String>> {
    let argc = u32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    let mut rest = &bytes[4..];
    let next = |rest: &mut &[u8]| -> Option<Vec<u8>> {
        let end = rest.iter().position(|&b| b == 0)?;
        let item = rest[..end].to_vec();
        *rest = &rest[end + 1..];
        Some(item)
    };
    next(&mut rest)?; // the executable path
    while rest.first() == Some(&0) {
        rest = &rest[1..];
    }
    for _ in 0..argc {
        next(&mut rest)?;
    }
    let mut env = HashMap::new();
    while let Some(item) = next(&mut rest) {
        if item.is_empty() {
            break;
        }
        let item = String::from_utf8_lossy(&item);
        if let Some((name, value)) = item.split_once('=') {
            env.insert(name.to_owned(), value.to_owned());
        }
    }
    Some(env)
}

/// The paths of the files `pid` has open.
fn open_files(pid: u32) -> Vec<PathBuf> {
    // SAFETY: a null buffer asks for the size only.
    let bytes = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDLISTFDS,
            0,
            std::ptr::null_mut(),
            0,
        )
    };
    if bytes <= 0 {
        return Vec::new();
    }
    let entry = std::mem::size_of::<libc::proc_fdinfo>();
    let mut fds = vec![
        libc::proc_fdinfo {
            proc_fd: 0,
            proc_fdtype: 0
        };
        bytes as usize / entry + 16
    ];
    let capacity = (fds.len() * entry) as i32;
    // SAFETY: the buffer is valid for `capacity` bytes.
    let got = unsafe {
        libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDLISTFDS,
            0,
            fds.as_mut_ptr().cast(),
            capacity,
        )
    };
    if got <= 0 {
        return Vec::new();
    }
    let mut paths = Vec::new();
    let mut info = vec![0u8; VNODE_PATH_INFO];
    for fd in &fds[..got as usize / entry] {
        if fd.proc_fdtype as i32 != libc::PROX_FDTYPE_VNODE {
            continue;
        }
        // SAFETY: the buffer is sized for `vnode_fdinfowithpath`.
        let n = unsafe {
            libc::proc_pidfdinfo(
                pid as i32,
                fd.proc_fd,
                PROC_PIDFDVNODEPATHINFO,
                info.as_mut_ptr().cast(),
                VNODE_PATH_INFO as i32,
            )
        };
        if n as usize != VNODE_PATH_INFO {
            continue;
        }
        let raw = &info[FILEINFO + VNODE_INFO..];
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        if end > 0 {
            paths.push(PathBuf::from(String::from_utf8_lossy(&raw[..end]).as_ref()));
        }
    }
    paths
}

/// Whether `pid` has one of `files` open, compared by canonical path.
fn holds(pid: u32, files: &[PathBuf]) -> bool {
    let wanted: Vec<PathBuf> = files
        .iter()
        .map(|f| f.canonicalize().unwrap_or_else(|_| f.clone()))
        .collect();
    open_files(pid).iter().any(|open| wanted.contains(open))
}

/// Every pid this user owns.
fn own_pids() -> Vec<u32> {
    // SAFETY: getuid cannot fail.
    let uid = unsafe { libc::getuid() };
    // SAFETY: a null buffer asks for the size only.
    let count = unsafe { libc::proc_listallpids(std::ptr::null_mut(), 0) };
    if count <= 0 {
        return Vec::new();
    }
    let mut pids = vec![0i32; count as usize + 64];
    let bytes = (pids.len() * std::mem::size_of::<i32>()) as i32;
    // SAFETY: the buffer is valid for `bytes` bytes.
    let got = unsafe { libc::proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
    if got <= 0 {
        return Vec::new();
    }
    pids[..got as usize]
        .iter()
        .filter(|&&pid| pid > 0)
        .map(|&pid| pid as u32)
        .filter(|&pid| bsd(pid).is_some_and(|b| b.uid == uid))
        .collect()
}

/// The pane and worktree in `env`, when Orca at `home` started it.
fn pane_of(env: &HashMap<String, String>, home: &Path) -> Option<(String, String)> {
    let pane = env.get(PANE_KEY).filter(|v| !v.is_empty())?;
    let worktree = env.get(WORKTREE_ID).filter(|v| !v.is_empty())?;
    // The hook endpoint lies in the data directory of the Orca that runs
    // the terminal; another Orca (a development build) has another one.
    let endpoint = Path::new(env.get(HOOK_ENDPOINT)?);
    if !endpoint.is_absolute()
        || endpoint
            .components()
            .any(|part| part == std::path::Component::ParentDir)
    {
        return None;
    }
    let canonical = |path: &Path| path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    (endpoint.starts_with(home) || canonical(endpoint).starts_with(canonical(home)))
        .then(|| (pane.clone(), worktree.clone()))
}

/// The one process in an Orca terminal of the Orca at `home` that has one
/// of `files` open (a Codex thread's rollout or writer lock), or that is
/// `pid` (a Claude Code CLI named by its own session registry). `None`
/// when there is none, or more than one.
pub fn orca_pane_process(home: &Path, files: &[PathBuf], pid: Option<u32>) -> Option<PaneProcess> {
    let candidates = match pid {
        Some(pid) => vec![pid],
        None => own_pids(),
    };
    let mut found = Vec::new();
    for pid in candidates {
        let Some(env) = environment(pid) else {
            continue;
        };
        let Some((pane, worktree)) = pane_of(&env, home) else {
            continue;
        };
        if pid_is_needed(pid, files) {
            let Some(info) = bsd(pid) else { continue };
            found.push(PaneProcess {
                pid,
                start: info.start,
                pane,
                worktree,
            });
        }
    }
    // A wrapper and the CLI it starts both inherit the pane; the one that
    // holds the thread is the CLI.
    match found.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

fn pid_is_needed(pid: u32, files: &[PathBuf]) -> bool {
    files.is_empty() || holds(pid, files)
}

/// Why `process` can no longer take a prompt typed into its pane, checked
/// right before one is: it exited or its pid was reused, it is not the
/// foreground of its terminal (so typing would reach something else, such
/// as the shell), it moved panes, or it let go of `files`.
pub fn pane_process_check(
    home: &Path,
    process: &PaneProcess,
    files: &[PathBuf],
) -> Result<(), String> {
    let info = bsd(process.pid).ok_or("the CLI in the Orca terminal has exited")?;
    if info.start != process.start {
        return Err("the CLI in the Orca terminal has exited".into());
    }
    if info.tdev == NODEV || info.tdev == 0 || info.pgid != info.tpgid {
        return Err("the CLI is not in the foreground of its Orca terminal".into());
    }
    let env = environment(process.pid).ok_or("the CLI's terminal could not be read")?;
    if pane_of(&env, home) != Some((process.pane.clone(), process.worktree.clone())) {
        return Err("the CLI's Orca terminal changed".into());
    }
    if !files.is_empty() && !holds(process.pid, files) {
        return Err("the CLI no longer has this conversation open".into());
    }
    Ok(())
}

/// The pid of the Claude Code CLI whose session registry names `session`,
/// under `config` (`~/.claude` or `CLAUDE_CONFIG_DIR`).
pub fn claude_cli_pid(config: &Path, session: &str) -> Option<u32> {
    let entries = std::fs::read_dir(config.join("sessions")).ok()?;
    let mut found = None;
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
        let Ok(bytes) = std::fs::read(&path) else {
            continue;
        };
        let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            continue;
        };
        if value["pid"].as_u64() == Some(u64::from(pid))
            && value["sessionId"].as_str() == Some(session)
            && bsd(pid).is_some()
        {
            if found.is_some() {
                return None;
            }
            found = Some(pid);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn procargs(argv: &[&str], env: &[&str]) -> Vec<u8> {
        let mut bytes = (argv.len() as u32).to_ne_bytes().to_vec();
        bytes.extend_from_slice(b"/usr/bin/example\0\0\0\0");
        for item in argv.iter().chain(env) {
            bytes.extend_from_slice(item.as_bytes());
            bytes.push(0);
        }
        bytes.push(0);
        bytes
    }

    #[test]
    fn reads_the_environment_after_the_arguments() {
        let bytes = procargs(
            &["codex", "--yolo"],
            &["ORCA_PANE_KEY=tab-1:0", "EMPTY=", "PATH=/bin"],
        );
        let env = parse_procargs(&bytes).unwrap();
        assert_eq!(
            env.get("ORCA_PANE_KEY").map(String::as_str),
            Some("tab-1:0")
        );
        assert_eq!(env.get("EMPTY").map(String::as_str), Some(""));
        assert!(!env.contains_key("codex") && !env.contains_key("--yolo"));
        assert!(parse_procargs(&[1, 0]).is_none());
    }

    #[test]
    fn this_process_shows_its_own_environment_and_open_files() {
        let env = environment(std::process::id()).unwrap();
        assert!(env.contains_key("PATH") || env.contains_key("HOME"));
        let dir = std::env::temp_dir().join(format!("muster-pane-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("rollout.jsonl");
        let held = std::fs::File::create(&file).unwrap();
        assert!(holds(std::process::id(), std::slice::from_ref(&file)));
        assert!(!holds(std::process::id(), &[dir.join("other.jsonl")]));
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_orcas_own_terminals_count() {
        let home = std::env::temp_dir().join(format!("muster-orca-home-{}", std::process::id()));
        std::fs::create_dir_all(home.join("agent-hooks")).unwrap();
        let env = |endpoint: &Path| {
            HashMap::from([
                (PANE_KEY.to_owned(), "tab-1:0".to_owned()),
                (WORKTREE_ID.to_owned(), "repo::/w".to_owned()),
                (HOOK_ENDPOINT.to_owned(), endpoint.display().to_string()),
            ])
        };
        std::fs::write(home.join("agent-hooks/endpoint.env"), "").unwrap();
        let ours = env(&home.join("agent-hooks/endpoint.env"));
        assert_eq!(
            pane_of(&ours, &home),
            Some(("tab-1:0".to_owned(), "repo::/w".to_owned()))
        );
        assert_eq!(
            pane_of(&env(Path::new("/elsewhere/endpoint.env")), &home),
            None
        );
        assert_eq!(
            pane_of(&env(&home.join("../elsewhere/endpoint.env")), &home),
            None
        );
        let mut no_pane = ours.clone();
        no_pane.insert(PANE_KEY.to_owned(), String::new());
        assert_eq!(pane_of(&no_pane, &home), None);
        let _ = std::fs::remove_dir_all(&home);
    }
}
