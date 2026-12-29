//! Bounded JSONL transport and owned child lifetime. No shell and no Node shim.
use super::*;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{oneshot, watch};

// Keep provider error fields private to this exchange. They may contain local paths.
enum Reply {
    Value(Value),
    Refusal(Value),
}
impl Reply {
    fn result(self) -> Result<Value, Error> {
        match self {
            Self::Value(v) => Ok(v),
            Self::Refusal(_) => Err(Error::Conflict(crate::display!(
                agent_errors::CLI_AGENT_REFUSED_REQUEST
            ))),
        }
    }

    /// None is positive evidence for one exact unsaved thread (ADR 0005).
    fn resumed(self, thread: &str) -> Result<Option<Value>, Error> {
        match self.resume_outcome(thread) {
            Resumed::Thread(reply) => Ok(Some(reply)),
            Resumed::NoRollout => Ok(None),
            Resumed::OtherWriter => Err(Error::Conflict(crate::display!(
                agent_errors::CODEX_OTHER_WRITER
            ))),
            Resumed::Refused => Err(Error::Conflict(crate::display!(
                agent_errors::CODEX_RESUME_REFUSED
            ))),
        }
    }

    fn resume_outcome(self, thread: &str) -> Resumed {
        let error = match self {
            Self::Value(reply) => return Resumed::Thread(reply),
            Self::Refusal(error) => error,
        };
        if error["code"].as_i64() == Some(-32600)
            && let Some(message) = error["message"].as_str()
        {
            if !thread.is_empty()
                && message.strip_prefix("no rollout found for thread id ") == Some(thread)
            {
                return Resumed::NoRollout;
            }
            // Codex 0.177 and 0.178 refuse a thread whose writer lock
            // another process holds with these words (ADR 0005).
            if message.contains("already has an active writer") {
                return Resumed::OtherWriter;
            }
        }
        Resumed::Refused
    }
}

/// What Codex answered a `thread/resume`. The refusal's own words stay
/// here: they may name local paths.
pub(crate) enum Resumed {
    Thread(Value),
    /// No saved rollout of this exact thread.
    NoRollout,
    /// Another process holds the thread's writer lock.
    OtherWriter,
    Refused,
}

/// Who reads a child's frames that are not replies, and learns that it
/// exited: the CLI runtime's journal, or the turn a closed app's thread
/// continues in (ADR 0005).
pub(crate) trait Owner: Send + Sync {
    /// `Some` is a reply the child needs at once.
    fn event(&self, session: &str, generation: &str, frame: &Value)
    -> Result<Option<Value>, Error>;
    fn exited(&self, session: &str, generation: &str);
}

pub(crate) struct Process {
    /// `None` once End process closed it (ADR 0008): the child reads EOF,
    /// and every later write answers that the child exited.
    stdin: tokio::sync::Mutex<Option<tokio::process::ChildStdin>>,
    waiting: Mutex<HashMap<String, oneshot::Sender<Reply>>>,
    next: AtomicU64,
    stop: watch::Sender<bool>,
    pub dead: AtomicBool,
    pub generation: String,
    pub claude: bool,
    /// The CLI's model catalog as it answered (Claude's `initialize`
    /// `models`, Codex's `model/list` pages), once read (ADR 0010).
    pub models: Mutex<Option<Vec<Value>>>,
    /// The model and effort the CLI reports running (Codex's thread).
    pub reported: Mutex<(String, String)>,
    /// Codex: this child has started or resumed the session's thread. A
    /// child that only read options has none (ADR 0010).
    pub thread: AtomicBool,
    /// Held while the thread is started or resumed, so two sends racing on
    /// a new child open one thread.
    pub opening: tokio::sync::Mutex<()>,
    /// The version the CLI reported when it initialized (Codex's
    /// `userAgent`, Claude's `claude_code_version`); empty when unknown.
    pub version: Mutex<String>,
    /// Claude: started with `--prompt-suggestions` (ADR 0010).
    pub suggestions: AtomicBool,
    /// Claude: this child was asked to resume a conversation the CLI no
    /// longer has, and said so before exiting (ADR 0008).
    pub resume_missing: AtomicBool,
    /// Set once the child's output has been read to its end.
    ended: watch::Sender<bool>,
    /// Set once the child has been waited for: after its process group was
    /// sent SIGTERM, then SIGKILL if it outlived 3 seconds, or at once when
    /// it exited by itself (ADR 0008).
    reaped: watch::Receiver<bool>,
}
impl Process {
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        program: &Path,
        args: &[String],
        cwd: &str,
        claude: bool,
        owner: Weak<dyn Owner>,
        session: String,
        path: Option<&std::ffi::OsStr>,
        env: &[(String, String)],
        gateway: Option<&Arc<gateway::Launch>>,
    ) -> Result<Arc<Self>, Error> {
        let mut cmd = tokio::process::Command::new(program);
        cmd.args(args)
            .current_dir(cwd)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        // A launchd PATH is often minimal. Resolve the executable ourselves and
        // keep project-local node_modules and cwd out of executable lookup.
        cmd.env_remove("CLAUDECODE")
            .env_remove("CLAUDE_CODE_ENTRYPOINT");
        // What the session runs is looked up on the child's PATH, which
        // gains the user's directories the daemon's lacks (ADR 0008).
        if let Some(path) = path {
            cmd.env("PATH", path);
        }
        // The session's own environment, already validated by the caller.
        // It is applied last so it wins over the daemon's, which is the
        // point: these are the variables this task needs and the daemon
        // cannot hold, such as a per-task credential. Values are never
        // logged here or anywhere else in this layer.
        for (name, value) in env {
            cmd.env(name, value);
        }
        if let Some(gateway) = gateway {
            gateway.configure(&mut cmd, claude);
        }
        #[cfg(unix)]
        cmd.process_group(0);
        let mut child = cmd
            .spawn()
            .map_err(|_| unavailable("CLI agent could not start; check its installation"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| unavailable("CLI output unavailable"))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| unavailable("CLI input unavailable"))?;
        let (stop, mut stopped) = watch::channel(false);
        let (reap, reaped) = watch::channel(false);
        let generation = random();
        let process = Arc::new(Self {
            stdin: tokio::sync::Mutex::new(Some(stdin)),
            waiting: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
            stop,
            dead: AtomicBool::new(false),
            generation: generation.clone(),
            claude,
            models: Mutex::new(None),
            reported: Mutex::new(Default::default()),
            thread: AtomicBool::new(false),
            opening: tokio::sync::Mutex::new(()),
            version: Mutex::new(String::new()),
            suggestions: AtomicBool::new(false),
            resume_missing: AtomicBool::new(false),
            ended: watch::channel(false).0,
            reaped,
        });
        let weak = Arc::downgrade(&process);
        let lease = gateway.cloned();
        tokio::spawn(async move {
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                let read = async {
                    (&mut reader)
                        .take(8 * 1024 * 1024 + 1)
                        .read_line(&mut line)
                        .await
                };
                // Output already written is read before an exit is noticed:
                // a child that reports why it stops and exits at once must
                // not lose that report (ADR 0008).
                tokio::select! {
                    biased;
                    _ = stopped.changed() => break,
                    _ = async { match &lease { Some(g) => g.revoked().await, None => std::future::pending().await } } => break,
                    result = read => {
                        if !matches!(result, Ok(n) if n > 0 && n <= 8 * 1024 * 1024) { break; }
                        let Ok(frame) = serde_json::from_str::<Value>(&line) else { break; };
                        let Some(p) = weak.upgrade() else { break; };
                        if p.deliver(&frame) { continue; }
                        if let Some(runtime) = owner.upgrade() {
                            match runtime.event(&session, &p.generation, &frame) {
                                Ok(Some(reply)) => { let _ = p.write(reply).await; }
                                Ok(None) => {}
                                Err(_) => break,
                            }
                        } else { break; }
                    }
                    _ = child.wait() => break,
                }
            }
            let process = weak.upgrade();
            if let Some(p) = &process {
                p.dead.store(true, Ordering::Release);
                // Dropping the senders wakes every pending exchange with unknown().
                p.waiting.lock().unwrap().clear();
            }
            // Reported even when the last handle went before this task ran,
            // as when a failed send drops the child it just stopped: the
            // session must not keep the generation of a child that is gone,
            // or the catalog would offer End process for it (ADR 0008). The
            // owner ignores a generation that is no longer the session's.
            if let Some(runtime) = owner.upgrade() {
                runtime.exited(&session, &generation);
            }
            if let Some(p) = process {
                p.ended.send_replace(true);
            }
            // The child remains unreaped until its process group is stopped,
            // avoiding signalling a reused PID. No PID from a state file is used.
            #[cfg(unix)]
            if let Some(pid) = child.id() {
                unsafe {
                    libc::kill(-(pid as i32), libc::SIGTERM);
                }
            }
            if tokio::time::timeout(Duration::from_secs(3), child.wait())
                .await
                .is_err()
            {
                #[cfg(unix)]
                if let Some(pid) = child.id() {
                    unsafe {
                        libc::kill(-(pid as i32), libc::SIGKILL);
                    }
                }
                let _ = child.kill().await;
                let _ = child.wait().await;
            }
            reap.send_replace(true);
        });
        Ok(process)
    }
    fn deliver(&self, frame: &Value) -> bool {
        // Not a turn: Claude Code found no conversation to resume and exits
        // before reading any input. Kept out of the journal (ADR 0008).
        if self.claude
            && frame["type"] == "result"
            && frame["startup_failure_reason"] == "resume_target_not_found"
        {
            self.resume_missing.store(true, Ordering::Release);
            return true;
        }
        let (key, value, failed) = if self.claude && frame["type"] == "control_response" {
            (
                frame["response"]["request_id"].as_str().map(str::to_owned),
                frame["response"]["response"].clone(),
                frame["response"]["subtype"] == "error",
            )
        } else if !self.claude && frame.get("method").is_none() && frame.get("id").is_some() {
            (
                Some(frame["id"].to_string()),
                frame["result"].clone(),
                frame.get("error").is_some(),
            )
        } else if self.claude && frame["type"] == "user" {
            // --replay-user-messages acknowledges the exact submitted UUID.
            (
                frame["uuid"].as_str().map(|s| format!("echo:{s}")),
                frame.clone(),
                false,
            )
        } else {
            return false;
        };
        if let Some(key) = key
            && let Some(sender) = self.waiting.lock().unwrap().remove(&key)
        {
            let _ = sender.send(if failed {
                Reply::Refusal(frame["error"].clone())
            } else {
                Reply::Value(value)
            });
            true
        } else {
            false
        }
    }
    pub async fn write(&self, frame: Value) -> Result<(), Error> {
        if self.dead.load(Ordering::Acquire) {
            return Err(unavailable("CLI process exited"));
        }
        let mut bytes = serde_json::to_vec(&frame).map_err(|_| unknown())?;
        bytes.push(b'\n');
        tokio::time::timeout(Duration::from_secs(10), async {
            let mut stdin = self.stdin.lock().await;
            // Closed by End process: nothing more reaches this child.
            let stdin = stdin
                .as_mut()
                .ok_or_else(|| unavailable("CLI process exited"))?;
            stdin.write_all(&bytes).await.map_err(|_| unknown())
        })
        .await
        .map_err(|_| unknown())?
    }
    pub async fn request(&self, method: &str, params: Value) -> Result<Value, Error> {
        self.request_within(method, params, Duration::from_secs(30))
            .await
    }
    pub async fn exchange(&self, key: String, frame: Value) -> Result<Value, Error> {
        self.exchange_within(key, frame, Duration::from_secs(30))
            .await?
            .result()
    }
    /// [`Self::request`] answered within `limit` rather than 30 seconds.
    pub async fn request_within(
        &self,
        method: &str,
        params: Value,
        limit: Duration,
    ) -> Result<Value, Error> {
        self.rpc(method, params, limit).await?.result()
    }
    pub(super) async fn resume(&self, params: Value, thread: &str) -> Result<Option<Value>, Error> {
        self.rpc("thread/resume", params, Duration::from_secs(30))
            .await?
            .resumed(thread)
    }
    /// `thread/resume`, with Codex's answer kept apart from a lost child.
    #[cfg(target_os = "macos")]
    pub(crate) async fn resume_thread(
        &self,
        params: Value,
        thread: &str,
    ) -> Result<Resumed, Error> {
        Ok(self
            .rpc("thread/resume", params, Duration::from_secs(30))
            .await?
            .resume_outcome(thread))
    }
    async fn rpc(&self, method: &str, params: Value, limit: Duration) -> Result<Reply, Error> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let frame = if self.claude {
            json!({"type":"control_request","request_id":id.to_string(),"request":params})
        } else {
            json!({"id":id,"method":method,"params":params})
        };
        self.exchange_within(id.to_string(), frame, limit).await
    }
    async fn exchange_within(
        &self,
        key: String,
        frame: Value,
        limit: Duration,
    ) -> Result<Reply, Error> {
        let (sender, receiver) = oneshot::channel();
        self.waiting.lock().unwrap().insert(key.clone(), sender);
        let result = async {
            self.write(frame).await?;
            tokio::time::timeout(limit, receiver)
                .await
                .map_err(|_| unknown())?
                .map_err(|_| unknown())
        }
        .await;
        self.waiting.lock().unwrap().remove(&key);
        result
    }
    pub fn stop(&self) {
        let _ = self.stop.send(true);
    }
    /// End process (ADR 0008): stops this child, then closes its input, so
    /// a CLI exits on EOF even where nothing signals it (Windows) and sooner
    /// where its process group gets SIGTERM, and waits up to `limit` until
    /// it is reaped. A child still there after `limit` was told to stop and
    /// may yet exit, so that is an unknown outcome, never a refusal.
    pub async fn end(&self, limit: Duration) -> Result<(), Error> {
        self.stop();
        tokio::time::timeout(limit, async {
            // A write in progress holds the input for at most its own
            // 10 seconds; the wait for it counts against `limit`.
            drop(self.stdin.lock().await.take());
            self.reaped().await;
        })
        .await
        .map_err(|_| Error::UnknownOutcome(crate::display!(agent_errors::END_PROCESS_CLI_NO_EXIT)))
    }
    /// Waits until this child's output has been read to its end.
    pub async fn ended(&self) {
        let _ = self.ended.subscribe().wait_for(|ended| *ended).await;
    }
    /// Waits until this child has been waited for, its process group
    /// signalled first unless it exited by itself (ADR 0008). A child that
    /// exited by itself leaves its group unsignalled: what it started may
    /// outlive it.
    pub async fn reaped(&self) {
        let _ = self.reaped.clone().wait_for(|reaped| *reaped).await;
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::time::Instant;

    struct Quiet;
    impl Owner for Quiet {
        fn event(&self, _: &str, _: &str, _: &Value) -> Result<Option<Value>, Error> {
            Ok(None)
        }
        fn exited(&self, _: &str, _: &str) {}
    }

    fn shell(script: &str, cwd: &Path, owner: &Arc<dyn Owner>) -> Arc<Process> {
        Process::spawn(
            Path::new("/bin/sh"),
            &["-c".into(), script.into()],
            cwd.to_str().unwrap(),
            true,
            Arc::downgrade(owner),
            "session".into(),
            None,
            &[],
            None,
        )
        .unwrap()
    }

    fn alive(pid: i32) -> bool {
        unsafe { libc::kill(pid, 0) == 0 }
    }

    /// ADR 0008: `reaped` fires only once the child is waited for, and by
    /// then what the child started in its process group was signalled too.
    /// Only processes this test spawns are signalled.
    #[tokio::test]
    async fn a_stopped_child_is_reaped_with_its_process_group() {
        let cwd = tempfile::tempdir().unwrap();
        let owner: Arc<dyn Owner> = Arc::new(Quiet);
        let process = shell(
            "sleep 30 & echo $! > grandchild.tmp; mv grandchild.tmp grandchild; wait",
            cwd.path(),
            &owner,
        );
        let file = cwd.path().join("grandchild");
        let deadline = Instant::now() + Duration::from_secs(5);
        while !file.exists() {
            assert!(
                Instant::now() < deadline,
                "the shell never started its child"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let grandchild: i32 = std::fs::read_to_string(&file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        assert!(alive(grandchild));
        assert!(
            tokio::time::timeout(Duration::from_millis(300), process.reaped())
                .await
                .is_err(),
            "reaped before anything stopped it"
        );
        process.stop();
        tokio::time::timeout(Duration::from_secs(8), process.reaped())
            .await
            .expect("the stopped child was never reaped");
        assert!(process.dead.load(Ordering::Acquire));
        // The grandchild got the group's SIGTERM; whoever reaps it next
        // (the shell or launchd) does so within moments.
        let deadline = Instant::now() + Duration::from_secs(3);
        while alive(grandchild) {
            assert!(
                Instant::now() < deadline,
                "the child's process group outlived it"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Waits until the shell this test started has created `name`.
    async fn created(cwd: &Path, name: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !cwd.join(name).exists() {
            assert!(Instant::now() < deadline, "the shell never wrote {name}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// ADR 0008: End closes the child's input after stopping it, so a CLI
    /// that ignores SIGTERM, as on Windows where nothing signals it, still
    /// exits by itself on EOF rather than being killed. The shell and its
    /// `cat` ignore SIGTERM; `ended` is written only after `cat` read EOF.
    #[tokio::test]
    async fn ending_a_child_closes_its_input() {
        let cwd = tempfile::tempdir().unwrap();
        let owner: Arc<dyn Owner> = Arc::new(Quiet);
        let process = shell(
            "trap '' TERM; : > ready; cat > /dev/null; : > ended",
            cwd.path(),
            &owner,
        );
        created(cwd.path(), "ready").await;
        process.end(Duration::from_secs(8)).await.unwrap();
        assert!(
            cwd.path().join("ended").exists(),
            "the child was killed before it read EOF"
        );
        assert!(process.dead.load(Ordering::Acquire));
        let wrote = process.write(json!({})).await;
        assert!(matches!(wrote, Err(Error::Unavailable(_))), "{wrote:?}");
    }

    /// ADR 0008: a child still there when End's wait runs out was told to
    /// stop and may yet exit, so End answers an unknown outcome. The test
    /// kills the `sleep` it started itself rather than wait for the
    /// reader's SIGKILL.
    #[tokio::test]
    async fn a_child_that_outlives_the_wait_is_an_unknown_outcome() {
        let cwd = tempfile::tempdir().unwrap();
        let owner: Arc<dyn Owner> = Arc::new(Quiet);
        let process = shell(
            "trap '' TERM; echo $$ > pid.tmp; mv pid.tmp pid; exec sleep 30",
            cwd.path(),
            &owner,
        );
        created(cwd.path(), "pid").await;
        let pid: i32 = std::fs::read_to_string(cwd.path().join("pid"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let ended = process.end(Duration::from_millis(300)).await;
        assert!(
            matches!(&ended, Err(Error::UnknownOutcome(m)) if m.contains("8 seconds")),
            "{ended:?}"
        );
        assert!(alive(pid));
        unsafe {
            libc::kill(pid, libc::SIGKILL);
        }
        tokio::time::timeout(Duration::from_secs(5), process.reaped())
            .await
            .expect("the killed child was never reaped");
    }

    /// A write after the input was closed answers that the child exited,
    /// even while the child itself is still running.
    #[tokio::test]
    async fn a_closed_input_refuses_writes() {
        let cwd = tempfile::tempdir().unwrap();
        let owner: Arc<dyn Owner> = Arc::new(Quiet);
        let process = shell("exec sleep 30", cwd.path(), &owner);
        assert!(process.write(json!({})).await.is_ok());
        drop(process.stdin.lock().await.take());
        assert!(!process.dead.load(Ordering::Acquire));
        let wrote = process.write(json!({})).await;
        assert!(
            matches!(&wrote, Err(Error::Unavailable(m)) if m.contains("exited")),
            "{wrote:?}"
        );
        process.stop();
        tokio::time::timeout(Duration::from_secs(5), process.reaped())
            .await
            .expect("the stopped child was never reaped");
    }

    /// A child that exits by itself is reaped without being stopped.
    #[tokio::test]
    async fn a_child_that_exits_by_itself_is_reaped() {
        let cwd = tempfile::tempdir().unwrap();
        let owner: Arc<dyn Owner> = Arc::new(Quiet);
        let process = shell("exit 0", cwd.path(), &owner);
        tokio::time::timeout(Duration::from_secs(5), process.reaped())
            .await
            .expect("a child that exited was never reaped");
        assert!(process.dead.load(Ordering::Acquire));
        // Reaped stays set for later callers.
        tokio::time::timeout(Duration::from_millis(100), process.reaped())
            .await
            .unwrap();
    }
}
