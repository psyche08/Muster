//! End process for a Claude desktop worker (ADR 0008): what its children
//! are, one SIGTERM to the worker's own pid, and whether it is still alive.
//! `muster_agent`'s `end_desktop_process` decides whether to call
//! [`terminate_worker`] at all; nothing here chooses a process.
//!
//! The only children a worker may have when it is ended are git's
//! fsmonitor daemons, each behind the `/bin/sh` wrapper Claude Code starts
//! it with. The wrapper watches the worker's end of a pipe and stops its
//! own process group when the worker exits, so it is not work the person
//! would lose. Any other child is: a shell, a build, a background task.
//! Arguments are read through `KERN_PROCARGS2`, for this user's processes
//! only, and an unreadable child counts as unknown, never as quiet.
use std::path::Path;

/// The script of Claude Code's fsmonitor wrapper, as it passes it to
/// `/bin/sh -c`.
const WRAPPER: &str = r#"exec 3<&0; "$@" & watcher=$!; (read -r _ <&3; kill 0) & stopper=$!; wait $watcher; kill $stopper"#;

/// The shells `/bin/sh` runs as on macOS: it execs the one
/// `/private/var/select/sh` names, so the kernel's executable path is that
/// shell while `argv[0]` stays `/bin/sh`. All are SIP-protected.
const SYSTEM_SHELLS: [&str; 4] = ["/bin/sh", "/bin/bash", "/bin/dash", "/bin/zsh"];

/// Git's global flags that take no value and that the wrapper's command
/// line may carry before `fsmonitor--daemon run`.
const GIT_FLAGS: [&str; 6] = [
    "--literal-pathspecs",
    "--no-optional-locks",
    "--no-pager",
    "--no-replace-objects",
    "--no-lazy-fetch",
    "--no-advice",
];

/// The most children a worker is read with; more reads as unknown.
const MAX_CHILDREN: usize = 1024;

/// Whether every child of `pid` is git's fsmonitor wrapper: `Some(true)`
/// with no children at all, `Some(false)` when any child is something
/// else, and `None` when a child's arguments cannot be read or the
/// children cannot be listed. Callers refuse unless it is `Some(true)`.
pub fn worker_children_quiet(pid: u32) -> Option<bool> {
    let children = children(pid)?;
    let mut unknown = false;
    for child in children {
        match arguments(child) {
            Some((exec, argv)) if !fsmonitor_wrapper(&exec, &argv) => return Some(false),
            Some(_) => {}
            None => unknown = true,
        }
    }
    (!unknown).then_some(true)
}

/// Sends one SIGTERM to `pid` itself: never a process group, never a
/// negative pid, never pid 0 or 1, and never Muster's own process.
/// `ESRCH` means the process is already gone.
pub fn terminate_worker(pid: u32) -> std::io::Result<()> {
    let target = i32::try_from(pid)
        .ok()
        .filter(|p| *p > 1 && pid != std::process::id())
        .ok_or_else(|| {
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "refused to signal this process",
            )
        })?;
    // SAFETY: a plain syscall on a positive pid above 1; no pointers.
    if unsafe { libc::kill(target, libc::SIGTERM) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Whether the process launched at `start` (as `codesign::process_start`)
/// still runs as `pid`. A read the kernel refuses counts as alive: only a
/// confirmed exit or a different process under the pid is gone.
pub fn alive(pid: u32, start: u64) -> bool {
    match super::codesign::observe_process_start(pid) {
        Ok(Some(now)) => now == start,
        Ok(None) => false,
        Err(_) => true,
    }
}

/// The direct children of `pid`, or `None` when the kernel does not list
/// them all.
fn children(pid: u32) -> Option<Vec<u32>> {
    let parent = i32::try_from(pid).ok().filter(|p| *p > 0)?;
    let mut pids = vec![0 as libc::pid_t; MAX_CHILDREN];
    let bytes = i32::try_from(std::mem::size_of_val(pids.as_slice())).ok()?;
    // SAFETY: the buffer is valid for `bytes` bytes of pids.
    let n = unsafe { libc::proc_listchildpids(parent, pids.as_mut_ptr().cast(), bytes) };
    // It answers how many pids it wrote. A full buffer may have left some out.
    let n = usize::try_from(n).ok().filter(|n| *n < MAX_CHILDREN)?;
    pids.truncate(n);
    pids.into_iter()
        .map(|p| u32::try_from(p).ok().filter(|p| *p > 0))
        .collect()
}

/// The executable path and arguments of `pid`, which must belong to this
/// user, from `KERN_PROCARGS2`.
fn arguments(pid: u32) -> Option<(String, Vec<String>)> {
    let mut mib = [
        libc::CTL_KERN,
        libc::KERN_PROCARGS2,
        i32::try_from(pid).ok()?,
    ];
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
    parse_arguments(&buffer[..size.min(buffer.len())])
}

/// `KERN_PROCARGS2`: argc, the executable path, padding NULs, then argc
/// NUL-terminated arguments (the environment follows and is not read).
fn parse_arguments(bytes: &[u8]) -> Option<(String, Vec<String>)> {
    let argc = u32::from_ne_bytes(bytes.get(..4)?.try_into().ok()?) as usize;
    if argc == 0 || argc > 4096 {
        return None;
    }
    let rest = bytes.get(4..)?;
    let end = rest.iter().position(|b| *b == 0)?;
    let exec = std::str::from_utf8(&rest[..end]).ok()?.to_owned();
    let mut at = end + rest[end..].iter().position(|b| *b != 0)?;
    let mut argv = Vec::with_capacity(argc);
    for _ in 0..argc {
        let len = rest.get(at..)?.iter().position(|b| *b == 0)?;
        argv.push(std::str::from_utf8(&rest[at..at + len]).ok()?.to_owned());
        at += len + 1;
    }
    Some((exec, argv))
}

/// Whether a process is Claude Code's fsmonitor wrapper: `/bin/sh -c
/// <WRAPPER> sh <absolute git> [git's global options] fsmonitor--daemon
/// run`, run by a system shell.
fn fsmonitor_wrapper(exec: &str, argv: &[String]) -> bool {
    let [sh, dash_c, script, name, git, rest @ ..] = argv else {
        return false;
    };
    if !SYSTEM_SHELLS.contains(&exec)
        || sh != "/bin/sh"
        || dash_c != "-c"
        || script != WRAPPER
        || name != "sh"
    {
        return false;
    }
    let git = Path::new(git);
    if !git.is_absolute() || git.file_name().is_none_or(|n| n != "git") {
        return false;
    }
    let [options @ .., daemon, run] = rest else {
        return false;
    };
    if daemon != "fsmonitor--daemon" || run != "run" {
        return false;
    }
    let mut options = options.iter();
    while let Some(option) = options.next() {
        match option.as_str() {
            "-c" | "-C" => {
                if options.next().is_none_or(|value| value.is_empty()) {
                    return false;
                }
            }
            flag if GIT_FLAGS.contains(&flag) => {}
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;
    use std::os::unix::process::CommandExt as _;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    fn strings(argv: &[&str]) -> Vec<String> {
        argv.iter().map(|s| (*s).to_owned()).collect()
    }

    /// The wrapper's shape, with synthetic options: what git's own command
    /// line carries before the daemon's subcommand.
    fn wrapper_argv(git: &str) -> Vec<String> {
        strings(&[
            "/bin/sh",
            "-c",
            WRAPPER,
            "sh",
            git,
            "-c",
            "protocol.ext.allow=never",
            "-c",
            "core.alternateRefsCommand=f() { exit 0; }; f",
            "--literal-pathspecs",
            "-c",
            "core.quotePath=false",
            "fsmonitor--daemon",
            "run",
        ])
    }

    #[test]
    fn only_the_fsmonitor_wrapper_run_by_a_system_shell_is_quiet() {
        let argv = wrapper_argv("/opt/example/bin/git");
        for shell in SYSTEM_SHELLS {
            assert!(fsmonitor_wrapper(shell, &argv), "{shell}");
        }
        assert!(!fsmonitor_wrapper("/tmp/sh", &argv));
        assert!(!fsmonitor_wrapper("/usr/local/bin/bash", &argv));
        let changed = |at: usize, value: &str| {
            let mut argv = argv.clone();
            argv[at] = value.to_owned();
            argv
        };
        for bad in [
            changed(0, "/bin/zsh"),
            changed(1, "-ic"),
            changed(2, "sleep 30"),
            changed(2, &format!("{WRAPPER}; sleep 30")),
            changed(3, "bash"),
            changed(4, "git"),
            changed(4, "/opt/example/bin/git-wrapper"),
            changed(4, "/opt/example/bin/sh"),
            changed(5, "--exec-path=/tmp"),
            changed(9, "--paginate"),
            changed(12, "fsmonitor--daemon-stop"),
            changed(13, "stop"),
        ] {
            assert!(!fsmonitor_wrapper("/bin/bash", &bad), "{bad:?}");
        }
        let mut trailing = argv.clone();
        trailing.push("extra".into());
        assert!(!fsmonitor_wrapper("/bin/bash", &trailing));
        let mut dangling = argv.clone();
        dangling.splice(5..7, ["-c".to_owned()]);
        assert!(!fsmonitor_wrapper("/bin/bash", &dangling));
        assert!(!fsmonitor_wrapper("/bin/bash", &argv[..5]));
        assert!(!fsmonitor_wrapper("/bin/bash", &[]));
        assert!(!fsmonitor_wrapper(
            "/bin/zsh",
            &strings(&["/bin/zsh", "-c", "sleep 30; :"])
        ));
    }

    #[test]
    fn reads_procargs2_and_refuses_what_does_not_add_up() {
        let mut bytes = 3u32.to_ne_bytes().to_vec();
        bytes.extend_from_slice(b"/bin/bash\0\0\0\0/bin/sh\0-c\0true\0HOME=/x\0\0");
        assert_eq!(
            parse_arguments(&bytes),
            Some(("/bin/bash".into(), strings(&["/bin/sh", "-c", "true"])))
        );
        let mut short = 4u32.to_ne_bytes().to_vec();
        short.extend_from_slice(b"/bin/bash\0/bin/sh\0-c\0true\0");
        assert_eq!(parse_arguments(&short), None);
        assert_eq!(parse_arguments(&0u32.to_ne_bytes()), None);
        assert_eq!(parse_arguments(b"\x01\0"), None);
    }

    /// A test-owned stand-in for a worker: a shell in a new process group
    /// that runs `child` as its child and holds the read end of a pipe the
    /// test owns, as Claude's worker holds its wrapper's stdin.
    fn worker(child: &[&str]) -> Child {
        Command::new("/bin/sh")
            .arg("-c")
            .arg("\"$@\"; :")
            .arg("worker")
            .args(child)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap()
    }

    /// Waits until `pid`'s children read the same twice in a row: a shell
    /// that just forked still shows its own arguments for a moment.
    fn settled(pid: u32) -> Option<bool> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut last = None;
        loop {
            std::thread::sleep(Duration::from_millis(100));
            let ready = children(pid).is_some_and(|c| !c.is_empty());
            let now = worker_children_quiet(pid);
            if ready && now.is_some() && now == last {
                return now;
            }
            assert!(Instant::now() < deadline, "children of {pid} never settled");
            last = now;
        }
    }

    /// Stops the test's own process group and reaps its leader.
    fn stop(mut child: Child) {
        let group = i32::try_from(child.id()).unwrap();
        assert!(group > 1 && child.id() != std::process::id());
        // SAFETY: the group the test created for this child alone.
        unsafe { libc::killpg(group, libc::SIGKILL) };
        let _ = child.wait();
    }

    #[test]
    fn a_wrapper_replica_reads_quiet_and_a_shell_child_does_not() {
        let temp = std::env::temp_dir().join(format!("muster-terminate-{}", std::process::id()));
        std::fs::create_dir_all(&temp).unwrap();
        let git = temp.join("git");
        std::fs::write(&git, "#!/bin/sh\nexec sleep 30\n").unwrap();
        std::fs::set_permissions(&git, std::fs::Permissions::from_mode(0o755)).unwrap();
        let argv = wrapper_argv(git.to_str().unwrap());
        let argv: Vec<&str> = argv.iter().map(String::as_str).collect();

        let quiet = worker(&argv);
        assert_eq!(settled(quiet.id()), Some(true));
        stop(quiet);

        let busy = worker(&["/bin/zsh", "-c", "sleep 30; :"]);
        assert_eq!(settled(busy.id()), Some(false));
        stop(busy);

        let _ = std::fs::remove_dir_all(&temp);

        let alone = Command::new("/bin/sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        assert_eq!(worker_children_quiet(alone.id()), Some(true));
        stop(alone);
    }

    #[test]
    fn one_sigterm_ends_a_test_owned_process_and_the_guards_refuse_the_rest() {
        let mut sleep = Command::new("/bin/sleep")
            .arg("30")
            .process_group(0)
            .spawn()
            .unwrap();
        let pid = sleep.id();
        let start = super::super::codesign::process_start(pid).unwrap();
        assert!(alive(pid, start));
        assert!(!alive(pid, start + 1));
        terminate_worker(pid).unwrap();
        let status = sleep.wait().unwrap();
        use std::os::unix::process::ExitStatusExt as _;
        assert_eq!(status.signal(), Some(libc::SIGTERM));
        // Reaped: the pid may now be anyone's, so it is never signalled again.
        assert!(!alive(pid, start));

        for refused in [0, 1, std::process::id(), u32::MAX, i32::MAX as u32 + 1] {
            assert_eq!(
                terminate_worker(refused).unwrap_err().kind(),
                std::io::ErrorKind::InvalidInput,
                "{refused}"
            );
        }
    }
}
