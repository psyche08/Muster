//! One long-lived shell in the Multica container for supervision (ADR 0456).
//!
//! Apple's per-container runtime helper keeps about 75 KB for every
//! `container exec` until the container stops. Supervision therefore opens one
//! `container exec -i` per container start and sends its probes and wrapper
//! checks through it; each request runs as a child of that shell inside the
//! guest and costs the host helper nothing.
use super::{Config, DAEMON_RECHECK, Manager, binary, io};
use crate::Error;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

/// Reads one request at a time: a one-line script, its argument count and one
/// argument per line. Runs the script with `sh -c` and answers
/// `done <status>`. The script's own output is discarded, so only answers
/// reach the host. End of input ends the shell.
pub(super) const SERVER: &str = r#"while IFS= read -r s && IFS= read -r n; do case $n in ''|*[!0-9]*) exit 2 ;; esac; set --; while [ "$n" -gt 0 ]; do IFS= read -r a || exit 0; set -- "$@" "$a"; n=$((n-1)); done; sh -c "$s" guest "$@" </dev/null >/dev/null 2>&1; printf 'done %s\n' "$?"; done"#;

/// The longest answer line read from the guest; anything longer is a broken
/// shell, not an answer.
const ANSWER_LIMIT: u64 = 32;

pub(super) struct Shell {
    container: String,
    incarnation: String,
    // Dropping the child kills the exec; the guest shell then reads end of
    // input and exits.
    child: tokio::process::Child,
    stdin: tokio::process::ChildStdin,
    stdout: BufReader<tokio::process::ChildStdout>,
}

/// The shell serving the current container start, and the start whose shell
/// last failed.
#[derive(Default)]
pub(super) struct State {
    shell: Option<Shell>,
    failed: Option<(String, String, Instant)>,
}

impl Shell {
    async fn call(&mut self, script: &str, args: &[&str]) -> std::io::Result<i32> {
        let mut request = format!("{script}\n{}\n", args.len());
        for arg in args {
            request.push_str(arg);
            request.push('\n');
        }
        self.stdin.write_all(request.as_bytes()).await?;
        self.stdin.flush().await?;
        let mut line = String::new();
        (&mut self.stdout)
            .take(ANSWER_LIMIT)
            .read_line(&mut line)
            .await?;
        line.strip_suffix('\n')
            .and_then(|l| l.strip_prefix("done "))
            .and_then(|status| status.parse().ok())
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidData, "guest shell"))
    }
}

impl Manager {
    /// Runs a one-line `script` with `args` in the guest through the shell
    /// serving this start of the container, starting that shell if needed.
    ///
    /// `None` when no shell can serve the request: the start is unknown, a
    /// value spans lines, or a shell for this start failed less than
    /// [`DAEMON_RECHECK`] ago. The caller then decides whether a one-shot exec
    /// is worth its cost. `Some(Err)` is the script's own failure.
    pub(super) async fn shell(
        &self,
        c: &Config,
        incarnation: &str,
        script: &str,
        args: &[&str],
        seconds: u64,
    ) -> Option<Result<(), Error>> {
        if incarnation.is_empty()
            || std::iter::once(script)
                .chain(args.iter().copied())
                .any(|value| value.contains(['\n', '\r']))
        {
            return None;
        }
        let mut state = self.guest_shell.lock().await;
        if state
            .shell
            .as_ref()
            .is_some_and(|s| s.container != c.container_name || s.incarnation != incarnation)
        {
            // That container or start is gone; so is its exec.
            state.shell = None;
        }
        if state
            .shell
            .as_mut()
            .is_some_and(|s| !matches!(s.child.try_wait(), Ok(None)))
        {
            // The exec ended within this start: count it as a failed shell.
            state.shell = None;
            state.failed = Some((c.container_name.clone(), incarnation.into(), Instant::now()));
        }
        if state.shell.is_none() {
            if state.failed.as_ref().is_some_and(|(name, start, at)| {
                *name == c.container_name && start == incarnation && at.elapsed() < DAEMON_RECHECK
            }) {
                return None;
            }
            match self.open_shell(c, incarnation) {
                Ok(shell) => state.shell = Some(shell),
                Err(error) => {
                    log::warn!("Multica guest shell did not start: {error}");
                    state.failed =
                        Some((c.container_name.clone(), incarnation.into(), Instant::now()));
                    return None;
                }
            }
        }
        let shell = state.shell.as_mut().expect("a shell was just ensured");
        let answer =
            tokio::time::timeout(Duration::from_secs(seconds), shell.call(script, args)).await;
        match answer {
            Ok(Ok(0)) => Some(Ok(())),
            Ok(Ok(status)) => Some(Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::APPLE_CONTAINER_FAILED,
                operation = "exec",
                status = status
            )))),
            Ok(Err(_)) | Err(_) => {
                // A stopped container, a killed exec or a stuck script: this
                // start gets no new shell until the recheck time has passed.
                state.shell = None;
                state.failed = Some((c.container_name.clone(), incarnation.into(), Instant::now()));
                None
            }
        }
    }

    fn open_shell(&self, c: &Config, incarnation: &str) -> Result<Shell, Error> {
        let executable = self.executable.clone().map(Ok).unwrap_or_else(binary)?;
        let mut child = tokio::process::Command::new(executable)
            .args([
                "exec",
                "-i",
                &c.container_name,
                "sh",
                "-c",
                SERVER,
                "muster-guest-shell",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(io)?;
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io(std::io::Error::other("guest shell pipes")));
        };
        Ok(Shell {
            container: c.container_name.clone(),
            incarnation: incarnation.into(),
            child,
            stdin,
            stdout: BufReader::new(stdout),
        })
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    /// A `container` that records its arguments and runs `exec -i … sh -c`
    /// on this machine, so the real guest shell script serves the requests.
    fn local_container(dir: &Path) -> std::path::PathBuf {
        let script = dir.join("container");
        std::fs::write(
            &script,
            r#"#!/bin/sh
root=$(dirname "$0")
printf '%s\n' "$*" >> "$root/calls"
test ! -f "$root/no-shell" || exit 1
case "$1 $2" in
  'exec -i') shift 3; exec "$@" ;;
  *) exit 0 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        script
    }

    fn fixture(dir: &Path) -> (Manager, Config) {
        let mut manager = Manager::new(dir);
        manager.executable = Some(local_container(dir));
        let c = Config {
            container_name: "mlt".into(),
            ..Default::default()
        };
        (manager, c)
    }

    fn execs(dir: &Path) -> usize {
        std::fs::read_to_string(dir.join("calls"))
            .map(|calls| calls.lines().count())
            .unwrap_or_default()
    }

    #[tokio::test]
    async fn one_exec_serves_every_request_of_a_container_start() {
        let dir = tempfile::tempdir().unwrap();
        let (manager, c) = fixture(dir.path());
        let present = dir.path().join("present");
        std::fs::write(&present, "").unwrap();
        let present = present.to_string_lossy().into_owned();
        let test_file = r#"test -f "$1""#;
        for _ in 0..100 {
            assert!(matches!(
                manager.shell(&c, "boot-a", test_file, &[&present], 5).await,
                Some(Ok(()))
            ));
        }
        assert!(matches!(
            manager
                .shell(&c, "boot-a", test_file, &["/no such file"], 5)
                .await,
            Some(Err(_))
        ));
        // Arguments keep their spaces and quotes; output never reaches the host.
        assert!(matches!(
            manager
                .shell(
                    &c,
                    "boot-a",
                    r#"echo noise; test "$1 $2" = "a 'b c""#,
                    &["a", "'b c"],
                    5
                )
                .await,
            Some(Ok(()))
        ));
        assert_eq!(execs(dir.path()), 1, "one exec for 102 requests");
        // Another start of the container gets its own shell.
        assert!(matches!(
            manager.shell(&c, "boot-b", "true", &[], 5).await,
            Some(Ok(()))
        ));
        assert_eq!(execs(dir.path()), 2);
        // An unknown start or a value that spans lines is not sent.
        assert!(manager.shell(&c, "", "true", &[], 5).await.is_none());
        assert!(
            manager
                .shell(&c, "boot-b", "true", &["a\nb"], 5)
                .await
                .is_none()
        );
        assert_eq!(execs(dir.path()), 2);
    }

    #[tokio::test]
    async fn a_broken_shell_is_dropped_and_retried_only_after_the_recheck_time() {
        let dir = tempfile::tempdir().unwrap();
        let (manager, c) = fixture(dir.path());
        assert!(manager.shell(&c, "boot-a", "true", &[], 5).await.is_some());
        // The exec ends, as when the container stops.
        manager
            .guest_shell
            .lock()
            .await
            .shell
            .as_mut()
            .unwrap()
            .child
            .start_kill()
            .unwrap();
        assert!(manager.shell(&c, "boot-a", "true", &[], 5).await.is_none());
        assert!(manager.guest_shell.lock().await.shell.is_none());
        assert!(manager.shell(&c, "boot-a", "true", &[], 5).await.is_none());
        assert_eq!(execs(dir.path()), 1, "no new exec within the recheck time");
        manager.guest_shell.lock().await.failed.as_mut().unwrap().2 -= DAEMON_RECHECK;
        assert!(matches!(
            manager.shell(&c, "boot-a", "true", &[], 5).await,
            Some(Ok(()))
        ));
        assert_eq!(execs(dir.path()), 2);
        // A script that does not answer in time ends its shell too.
        assert!(
            manager
                .shell(&c, "boot-a", "sleep 5", &[], 1)
                .await
                .is_none()
        );
        assert!(manager.guest_shell.lock().await.shell.is_none());
        // A shell that cannot start is not retried within the recheck time.
        std::fs::write(dir.path().join("no-shell"), "").unwrap();
        assert!(manager.shell(&c, "boot-c", "true", &[], 5).await.is_none());
        assert!(manager.shell(&c, "boot-c", "true", &[], 5).await.is_none());
        assert_eq!(execs(dir.path()), 3);
    }
}
