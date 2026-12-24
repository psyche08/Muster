//! Starting a desktop app in the background and hidden (ADR 0011). Launch
//! Services starts it with `-g`, so the person's frontmost app keeps the
//! foreground, and `-j`, so the new launch is hidden. It is the app the
//! person would start: when they open it later, Launch Services shows them
//! the same instance. Only an app with no running process is started, so
//! Muster never hides an app or brings one forward.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// How long `open` is given to hand the launch to Launch Services.
const OPEN_LIMIT: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_millis(100);

/// The arguments of `/usr/bin/open` for a hidden background launch of the
/// app `bundle_id`, with `args` for the new launch.
pub fn open_arguments(bundle_id: &str, args: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = ["-g", "-j", "-b", bundle_id]
        .into_iter()
        .map(str::to_owned)
        .collect();
    if !args.is_empty() {
        out.push("--args".into());
        out.extend(args.iter().map(|arg| (*arg).to_owned()));
    }
    out
}

/// Starts the app `bundle_id` hidden in the background when no process
/// runs its main executable (`executable`, a path suffix as in the agent's
/// app profiles). Whether `open` handed the launch to Launch Services.
/// Blocking for up to [`OPEN_LIMIT`].
pub fn start_hidden(bundle_id: &str, executable: &str, args: &[&str]) -> bool {
    if !super::procs::pids_by_executable_suffix(executable).is_empty() {
        return false;
    }
    let child = Command::new("/usr/bin/open")
        .args(open_arguments(bundle_id, args))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => {
            log::warn!("could not start {bundle_id}: {error}");
            return false;
        }
    };
    let deadline = Instant::now() + OPEN_LIMIT;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                if !status.success() {
                    log::warn!("Launch Services did not start {bundle_id}: {status}");
                }
                return status.success();
            }
            Ok(None) if Instant::now() < deadline => std::thread::sleep(POLL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                log::warn!("Launch Services did not answer for {bundle_id} in time");
                return false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_launch_is_hidden_in_the_background_with_arguments_for_a_new_instance() {
        assert_eq!(
            open_arguments("com.example.app", &["--background"]),
            [
                "-g",
                "-j",
                "-b",
                "com.example.app",
                "--args",
                "--background"
            ]
        );
        assert_eq!(
            open_arguments("com.example.app", &[]),
            ["-g", "-j", "-b", "com.example.app"]
        );
    }

    #[test]
    fn a_running_app_is_never_started_again() {
        // This test process runs: an app whose executable it names is
        // treated as running, and `open` is never called.
        let own = std::env::current_exe().unwrap();
        let name = own.file_name().unwrap().to_str().unwrap();
        assert!(!super::super::procs::pids_by_executable_suffix(name).is_empty());
        assert!(!start_hidden("com.example.never-opened", name, &[]));
    }
}
