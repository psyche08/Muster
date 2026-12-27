//! End process for a Claude desktop session (ADR 0008): one SIGTERM to the
//! idle worker Claude Code runs for it, and only after that worker was read
//! twice, each time from the live registry and the kernel.
//!
//! What it never does: signal a process group, a negative pid, pid 0 or 1,
//! or Muster itself; send SIGKILL or a second signal; drive a window. Every
//! doubt refuses before the signal and sends none. The conversation is
//! kept, and the app starts a worker for it again when the person next
//! sends a message there.
use crate::claude_peer::{Scan, scan_registry};
use crate::cli::Ended;
use crate::*;
use std::path::Path;

/// The operating system calls End process makes, injected so that a test
/// never reads or signals a real process.
#[derive(Clone)]
pub struct EndDeps {
    /// `pid`'s kernel launch time in microseconds when it is Claude Code's
    /// signed desktop worker under Claude's app, else `None`.
    pub worker: Arc<dyn Fn(u32) -> Option<u64> + Send + Sync>,
    /// Whether all of `pid`'s children are git's fsmonitor wrapper; `None`
    /// when that cannot be read.
    pub children_quiet: Arc<dyn Fn(u32) -> Option<bool> + Send + Sync>,
    /// One SIGTERM to `pid` itself. `ESRCH` means it was already gone.
    pub signal: Arc<dyn Fn(u32) -> std::io::Result<()> + Send + Sync>,
    /// Whether the process launched at `start` still runs as `pid`.
    pub alive: Arc<dyn Fn(u32, u64) -> bool + Send + Sync>,
    /// The time now, in unix seconds.
    pub now: Arc<dyn Fn() -> u64 + Send + Sync>,
}

/// How often a signalled worker is checked, and for how long.
const EXIT_POLL: Duration = Duration::from_millis(100);
const EXIT_WAIT: Duration = Duration::from_secs(5);

fn not_offered() -> Error {
    Error::Unavailable(crate::display!(daemon_errors::END_PROCESS_NOT_OFFERED))
}

fn not_verified() -> Error {
    Error::Conflict(crate::display!(agent_errors::END_PROCESS_NOT_VERIFIED))
}

fn background_work() -> Error {
    Error::Conflict(crate::display!(agent_errors::END_PROCESS_BACKGROUND_WORK))
}

fn finish_turn_first() -> Error {
    Error::Conflict(crate::display!(agent_errors::END_PROCESS_FINISH_TURN_FIRST))
}

impl AgentService {
    /// Ends the idle Claude Code worker serving desktop session `id`.
    /// `Stopped` once it has exited; `NotRunning` when no worker is
    /// registered for the session, or it was gone before the signal.
    /// Refusals send no signal. A worker still alive 5 s after the one
    /// SIGTERM is `UnknownOutcome`, and nothing further is sent.
    pub async fn end_desktop_process(
        self: &Arc<Self>,
        id: &str,
        deps: &EndDeps,
    ) -> Result<Ended, Error> {
        let one = self.ending.lock().await;
        let Some(worker) = self
            .off_runtime(id, deps, |agent, id, deps| {
                agent.registered_worker(id, deps)
            })
            .await?
        else {
            return Ok(Ended::NotRunning);
        };
        // A second full read: the session, the registry and the kernel must
        // still say the same, and the signal follows its last check in the
        // same blocking call.
        let Some((pid, start)) = self
            .off_runtime(id, deps, move |agent, id, deps| {
                agent.signal_unchanged(id, deps, worker)
            })
            .await?
        else {
            return Ok(Ended::NotRunning);
        };
        let deadline = tokio::time::Instant::now() + EXIT_WAIT;
        while (deps.alive)(pid, start) {
            if tokio::time::Instant::now() >= deadline {
                return Err(Error::UnknownOutcome(crate::display!(
                    agent_errors::END_PROCESS_NO_EXIT
                )));
            }
            tokio::time::sleep(EXIT_POLL).await;
        }
        self.forget_worker(id);
        // The worker is gone; a catalog rescan does not hold up another End.
        drop(one);
        self.rescan().await;
        Ok(Ended::Stopped)
    }

    /// Runs `read` of session `id` off the async runtime. A read that did
    /// not finish refuses: nothing after a signal can fail, so it sent none.
    async fn off_runtime<T: Send + 'static>(
        self: &Arc<Self>,
        id: &str,
        deps: &EndDeps,
        read: impl FnOnce(&Self, &str, &EndDeps) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let (agent, id, deps) = (self.clone(), id.to_owned(), deps.clone());
        tokio::task::spawn_blocking(move || read(&agent, &id, &deps))
            .await
            .map_err(|_| not_verified())?
    }

    /// The second full read of session `id`'s worker and, only when it
    /// finds `worker` again, one SIGTERM to that pid right after the read's
    /// last check. The pid and launch time signalled; `None` when no worker
    /// is registered any more, or it was gone before the signal.
    fn signal_unchanged(
        &self,
        id: &str,
        deps: &EndDeps,
        worker: (u32, u64),
    ) -> Result<Option<(u32, u64)>, Error> {
        match self.registered_worker(id, deps)? {
            None => return Ok(None),
            Some(again) if again != worker => return Err(not_verified()),
            Some(_) => {}
        }
        let (pid, _) = worker;
        match (deps.signal)(pid) {
            Ok(()) => {
                log::info!("End process: sent SIGTERM to the Claude Code worker {pid} of {id}");
                Ok(Some(worker))
            }
            Err(e) if e.raw_os_error() == Some(libc::ESRCH) => {
                self.forget_worker(id);
                Ok(None)
            }
            Err(e) => {
                log::warn!("End process: SIGTERM to Claude Code worker {pid} failed: {e}");
                Err(not_verified())
            }
        }
    }

    /// One full read of session `id`'s worker: its pid and kernel launch
    /// time when it may be ended, `None` when no worker is registered for
    /// it. The slow kernel and children checks come first. The session's
    /// own gates and a re-read of the registration, the state a new turn
    /// changes, come last, so the read ends on them.
    fn registered_worker(&self, id: &str, deps: &EndDeps) -> Result<Option<(u32, u64)>, Error> {
        // Cheap: a session End does not cover, or one at work, refuses
        // before any process is read.
        self.end_gates(id)?;
        let home = self.config.claude_home.as_ref().ok_or_else(not_offered)?;
        let registry = home.join("sessions");
        let Some(registration) = registered(&registry, id)? else {
            return Ok(None);
        };
        let now = (deps.now)();
        idle_worker(&registration, now)?;
        let pid = registration.process.pid;
        if i32::try_from(pid).is_ok_and(|p| p <= 1) || pid > i32::MAX as u32 {
            return Err(not_verified());
        }
        if pid == std::process::id() {
            return Err(not_verified());
        }
        // The kernel's launch, to the second Claude records, and its signer
        // and lineage: a reused pid is never this worker.
        let start = (deps.worker)(pid).ok_or_else(not_verified)?;
        if start / 1_000_000 != registration.process.start / 1_000_000 {
            return Err(not_verified());
        }
        match (deps.children_quiet)(pid) {
            Some(true) => {}
            Some(false) => return Err(background_work()),
            None => return Err(not_verified()),
        }
        // Last, what a new turn changes: the session's gates, then the
        // registration, which must still be this worker, idle since the
        // same moment.
        self.end_gates(id)?;
        let again = registered(&registry, id)?.ok_or_else(not_verified)?;
        idle_worker(&again, now)?;
        if again.process != registration.process || again.status_unix != registration.status_unix {
            return Err(not_verified());
        }
        Ok(Some((pid, start)))
    }

    /// What End process checks of session `id` itself, reading no process:
    /// each read runs it first and again after the slow checks.
    fn end_gates(&self, id: &str) -> Result<(), Error> {
        let (d, summary, descendants) = {
            let inner = self.inner.lock().unwrap();
            let missing = || {
                Error::NotFound(crate::display!(
                    daemon_errors::SESSION_MISSING,
                    session = id
                ))
            };
            let d = inner.catalog.get(id).cloned().ok_or_else(missing)?;
            let summary = Self::project_summary(&inner, id).ok_or_else(missing)?;
            let descendants = Self::descendant_activity(&inner, true).contains_key(id);
            (d, summary, descendants)
        };
        let declared =
            profile::app(d.provider.as_str()).is_some_and(|a| a.capabilities.end_process);
        if !declared
            || crate::claude_peer::local_id(&d) != Some(id)
            || d.archived
            || summary.mode != "code"
            || summary.read_only
        {
            return Err(not_offered());
        }
        if let Some(held) = self.end_hold(id, &d) {
            return Err(held);
        }
        if matches!(summary.state.as_str(), "running" | "waiting_approval") {
            return Err(finish_turn_first());
        }
        if descendants {
            return Err(background_work());
        }
        Ok(())
    }

    /// What holds a Claude desktop session apart from its own worker:
    /// another app drives it, a prompt, question or queued message waits,
    /// its last reply asks the person something, or a desktop write is not
    /// yet confirmed. `None` when nothing does.
    pub(crate) fn end_hold(&self, id: &str, d: &Discovered) -> Option<Error> {
        let excluded = self.inner.lock().unwrap().desktop_excluded(&self.config, d);
        if excluded || self.driven_by_plugin(id) {
            return Some(not_offered());
        }
        if !self.pending(id).is_empty()
            || crate::claude_peer::awaits_person(&d.path)
            || self.pending_desktop_write(id).is_some()
        {
            return Some(finish_turn_first());
        }
        None
    }

    /// Drops the ended worker's observation so no row offers End on it
    /// until the registry is read again.
    fn forget_worker(&self, id: &str) {
        if self.inner.lock().unwrap().runtime.remove(id).is_some() {
            let _ = self.events.send(Event::ListChanged);
        }
    }
}

/// Session `id`'s one registration in Claude Code's worker registry
/// `registry`; `None` when there is none.
fn registered(registry: &Path, id: &str) -> Result<Option<claude_runtime::Registration>, Error> {
    let found = match scan_registry(registry, id) {
        Scan::Missing => return Ok(None),
        Scan::Read {
            found,
            unreadable: 0,
        } => found,
        // A file it could not read might be another worker for it.
        Scan::Untrusted | Scan::Read { .. } => return Err(not_verified()),
    };
    let [(pid, bytes)] = found.as_slice() else {
        return if found.is_empty() {
            Ok(None)
        } else {
            Err(not_verified())
        };
    };
    claude_runtime::parse(bytes, *pid, &claude_runtime::PidDomain::Mac)
        .filter(|r| r.session == id)
        .map(Some)
        .ok_or_else(not_verified)
}

/// Whether `registration` is an interactive worker with its own peer
/// socket that has been idle for long enough at `now`.
fn idle_worker(registration: &claude_runtime::Registration, now: u64) -> Result<(), Error> {
    match registration.activity {
        SessionState::Idle => {}
        SessionState::Running | SessionState::WaitingApproval => {
            return Err(finish_turn_first());
        }
        _ => return Err(not_verified()),
    }
    let idle_long_enough = registration
        .idle_since()
        .is_some_and(|since| now >= since.saturating_add(ClaudeWorker::IDLE_FOR));
    if !registration.own_interactive() || !idle_long_enough {
        return Err(not_verified());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::Mutex;

    const ID: &str = "77d21975-c3ee-410a-b515-a4929b11cc2b";
    /// Above any pid macOS hands out: no real process is ever this worker.
    const PID: u32 = 777_777;
    const PROC_START: &str = "Tue Sep 29 01:28:03 2026";
    /// When the fixture worker turned idle, in unix seconds.
    const IDLE_SINCE: u64 = 1_790_650_000;

    fn start() -> u64 {
        model::parse_ts("2026-09-29T01:28:03Z") * 1_000_000
    }

    fn registration(pid: u32) -> serde_json::Value {
        serde_json::json!({"pid": pid, "sessionId": ID, "entrypoint": "claude-desktop",
            "pidDomain": "darwin", "procStart": PROC_START, "kind": "interactive",
            "status": "idle", "statusUpdatedAt": IDLE_SINCE * 1000,
            "messagingSocketPath": format!("/tmp/cc-socks/{pid}.sock")})
    }

    struct Fixture {
        _dir: tempfile::TempDir,
        registry: PathBuf,
        service: Arc<AgentService>,
    }

    impl Fixture {
        fn register(&self, pid: u32, record: &serde_json::Value) {
            let path = self.registry.join(format!("{pid}.json"));
            std::fs::write(&path, record.to_string()).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
    }

    /// A Claude desktop session discovered from a temporary home, and a
    /// private registry folder in it. Nothing reads `~/.claude`.
    async fn fixture() -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("claude");
        let project = home.join("projects/-repo");
        std::fs::create_dir_all(&project).unwrap();
        for (id, entrypoint) in [
            (ID, "claude-desktop"),
            ("88d21975-c3ee-410a-b515-a4929b11cc2b", "sdk-cli"),
        ] {
            std::fs::write(
                project.join(format!("{id}.jsonl")),
                format!(
                    "{{\"type\":\"user\",\"uuid\":\"u-{id}\",\"sessionId\":\"{id}\",\"cwd\":\"/repo\",\"entrypoint\":\"{entrypoint}\",\"message\":{{\"role\":\"user\",\"content\":\"Example task\"}}}}\n"
                ),
            )
            .unwrap();
        }
        let registry = home.join("sessions");
        std::fs::create_dir(&registry).unwrap();
        std::fs::set_permissions(&registry, std::fs::Permissions::from_mode(0o700)).unwrap();
        let service = AgentService::start(AgentConfig {
            codex_home: None,
            claude_home: Some(home),
            claude_desktop: None,
            deepseek_home: None,
            orca: Default::default(),
            poll: Duration::from_secs(3600),
            rescan: Duration::from_secs(3600),
            ..Default::default()
        });
        service.rescan().await;
        assert!(
            service
                .inner
                .lock()
                .unwrap()
                .catalog
                .get(ID)
                .is_some_and(|d| crate::claude_peer::local_id(d) == Some(ID)),
            "the fixture is a Claude desktop session"
        );
        let fixture = Fixture {
            _dir: dir,
            registry,
            service,
        };
        fixture.register(PID, &registration(PID));
        fixture
    }

    /// Fake OS calls: the worker verifies, its children are quiet, a
    /// signal is recorded and the worker exits once it has one.
    fn deps() -> (EndDeps, Arc<Mutex<Vec<u32>>>) {
        let signals = Arc::new(Mutex::new(Vec::new()));
        let sent = signals.clone();
        let exited = signals.clone();
        let deps = EndDeps {
            worker: Arc::new(|_| Some(start() + 12)),
            children_quiet: Arc::new(|_| Some(true)),
            signal: Arc::new(move |pid| {
                sent.lock().unwrap().push(pid);
                Ok(())
            }),
            alive: Arc::new(move |_, _| exited.lock().unwrap().is_empty()),
            now: Arc::new(|| IDLE_SINCE + ClaudeWorker::IDLE_FOR + 1),
        };
        (deps, signals)
    }

    fn is(error: &Error, key: &str) -> bool {
        error.named().is_some_and(|n| n.key.ends_with(key))
    }

    #[tokio::test(start_paused = true)]
    async fn one_sigterm_to_the_verified_worker_and_then_it_has_stopped() {
        let f = fixture().await;
        let (deps, signals) = deps();
        let ended = f.service.end_desktop_process(ID, &deps).await.unwrap();
        assert_eq!(ended, Ended::Stopped);
        let signals = signals.lock().unwrap().clone();
        assert_eq!(signals, vec![PID], "exactly one signal, to the pid itself");
        assert!(
            signals
                .iter()
                .all(|pid| i32::try_from(*pid).is_ok_and(|p| p > 1))
        );
    }

    /// Two Ends of one worker at once: the second waits for the first and
    /// then finds no worker to verify, so it sends nothing.
    #[tokio::test(start_paused = true)]
    async fn ends_at_once_send_one_signal() {
        let f = fixture().await;
        let (mut deps, signals) = deps();
        let gone = signals.clone();
        deps.worker = Arc::new(move |_| gone.lock().unwrap().is_empty().then(|| start() + 12));
        let (first, second) = tokio::join!(
            f.service.end_desktop_process(ID, &deps),
            f.service.end_desktop_process(ID, &deps)
        );
        let mut results = [first, second];
        results.sort_by_key(|r| r.is_err());
        assert_eq!(results[0].as_ref().unwrap(), &Ended::Stopped);
        let error = results[1].as_ref().unwrap_err();
        assert!(is(error, "end_process_not_verified"), "{error}");
        assert_eq!(*signals.lock().unwrap(), vec![PID]);
    }

    #[tokio::test(start_paused = true)]
    async fn a_worker_still_alive_after_five_seconds_is_unknown_and_gets_nothing_more() {
        let f = fixture().await;
        let (mut deps, signals) = deps();
        let checks = Arc::new(Mutex::new(0u32));
        let counted = checks.clone();
        deps.alive = Arc::new(move |_, _| {
            *counted.lock().unwrap() += 1;
            true
        });
        let began = tokio::time::Instant::now();
        let error = f.service.end_desktop_process(ID, &deps).await.unwrap_err();
        assert!(matches!(error, Error::UnknownOutcome(_)), "{error}");
        assert!(is(&error, "end_process_no_exit"), "{error}");
        assert!(began.elapsed() >= EXIT_WAIT);
        assert!(began.elapsed() < EXIT_WAIT + Duration::from_secs(1));
        assert_eq!(*signals.lock().unwrap(), vec![PID]);
        // Every 100 ms for 5 s, then nothing.
        assert_eq!(*checks.lock().unwrap(), 51);
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_registered_or_gone_before_the_signal_is_not_running() {
        let f = fixture().await;
        let (mut deps, signals) = deps();
        std::fs::remove_file(f.registry.join(format!("{PID}.json"))).unwrap();
        assert_eq!(
            f.service.end_desktop_process(ID, &deps).await.unwrap(),
            Ended::NotRunning
        );
        assert!(signals.lock().unwrap().is_empty());

        f.register(PID, &registration(PID));
        deps.signal = Arc::new(|_| Err(std::io::Error::from_raw_os_error(libc::ESRCH)));
        assert_eq!(
            f.service.end_desktop_process(ID, &deps).await.unwrap(),
            Ended::NotRunning
        );
    }

    /// Each doubt refuses before the signal, and none is sent.
    #[tokio::test(start_paused = true)]
    async fn every_mismatch_refuses_with_no_signal() {
        type Change = Box<dyn Fn(&Fixture, &mut EndDeps)>;
        let edit = |field: &'static str, value: serde_json::Value| -> Change {
            Box::new(move |f: &Fixture, _: &mut EndDeps| {
                let mut record = registration(PID);
                record[field] = value.clone();
                f.register(PID, &record);
            })
        };
        let cases: Vec<(&str, Change, &str)> = vec![
            (
                "busy",
                edit("status", "busy".into()),
                "end_process_finish_turn_first",
            ),
            (
                "waiting",
                edit("status", "waiting".into()),
                "end_process_finish_turn_first",
            ),
            (
                "unknown status",
                edit("status", "starting".into()),
                "end_process_not_verified",
            ),
            (
                "background kind",
                edit("kind", "background".into()),
                "end_process_not_verified",
            ),
            (
                "another socket",
                edit("messagingSocketPath", "/tmp/cc-socks/1.sock".into()),
                "end_process_not_verified",
            ),
            (
                "fresh status",
                edit("statusUpdatedAt", ((IDLE_SINCE + 60) * 1000).into()),
                "end_process_not_verified",
            ),
            (
                "no status time",
                edit("statusUpdatedAt", serde_json::Value::Null),
                "end_process_not_verified",
            ),
            (
                "other launch",
                edit("procStart", "Tue Sep 29 01:28:04 2026".into()),
                "end_process_not_verified",
            ),
            (
                "two registrations",
                Box::new(|f: &Fixture, _: &mut EndDeps| {
                    f.register(PID + 1, &registration(PID + 1));
                }),
                "end_process_not_verified",
            ),
            (
                "unreadable registration",
                Box::new(|f: &Fixture, _: &mut EndDeps| {
                    let path = f.registry.join("777779.json");
                    std::fs::write(&path, "{").unwrap();
                }),
                "end_process_not_verified",
            ),
            (
                "shared registry folder",
                Box::new(|f: &Fixture, _: &mut EndDeps| {
                    std::fs::set_permissions(&f.registry, std::fs::Permissions::from_mode(0o755))
                        .unwrap();
                }),
                "end_process_not_verified",
            ),
            (
                "unverified worker",
                Box::new(|_: &Fixture, deps: &mut EndDeps| deps.worker = Arc::new(|_| None)),
                "end_process_not_verified",
            ),
            (
                "worker launched another second",
                Box::new(|_: &Fixture, deps: &mut EndDeps| {
                    deps.worker = Arc::new(|_| Some(start() + 1_000_000));
                }),
                "end_process_not_verified",
            ),
            (
                "busy children",
                Box::new(|_: &Fixture, deps: &mut EndDeps| {
                    deps.children_quiet = Arc::new(|_| Some(false));
                }),
                "end_process_background_work",
            ),
            (
                "unreadable children",
                Box::new(|_: &Fixture, deps: &mut EndDeps| {
                    deps.children_quiet = Arc::new(|_| None);
                }),
                "end_process_not_verified",
            ),
            (
                "second read differs",
                Box::new(|_: &Fixture, deps: &mut EndDeps| {
                    let reads = Arc::new(Mutex::new(0u64));
                    deps.worker = Arc::new(move |_| {
                        let mut reads = reads.lock().unwrap();
                        *reads += 1;
                        Some(start() + *reads)
                    });
                }),
                "end_process_not_verified",
            ),
            (
                "busy by the second read",
                Box::new(|f: &Fixture, deps: &mut EndDeps| {
                    let registry = f.registry.clone();
                    deps.children_quiet = Arc::new(move |pid| {
                        let mut record = registration(pid);
                        record["status"] = "busy".into();
                        std::fs::write(registry.join(format!("{pid}.json")), record.to_string())
                            .unwrap();
                        Some(true)
                    });
                }),
                "end_process_finish_turn_first",
            ),
            (
                "pid 1",
                Box::new(|f: &Fixture, _: &mut EndDeps| {
                    std::fs::remove_file(f.registry.join(format!("{PID}.json"))).unwrap();
                    f.register(1, &registration(1));
                }),
                "end_process_not_verified",
            ),
            (
                "Muster's own pid",
                Box::new(|f: &Fixture, _: &mut EndDeps| {
                    std::fs::remove_file(f.registry.join(format!("{PID}.json"))).unwrap();
                    let own = std::process::id();
                    f.register(own, &registration(own));
                }),
                "end_process_not_verified",
            ),
            (
                "a pid that would be negative",
                Box::new(|f: &Fixture, _: &mut EndDeps| {
                    std::fs::remove_file(f.registry.join(format!("{PID}.json"))).unwrap();
                    let wraps = i32::MAX as u32 + 2;
                    f.register(wraps, &registration(wraps));
                }),
                "end_process_not_verified",
            ),
        ];
        for (name, change, key) in cases {
            let f = fixture().await;
            let (mut deps, signals) = deps();
            change(&f, &mut deps);
            let error = f.service.end_desktop_process(ID, &deps).await.unwrap_err();
            assert!(is(&error, key), "{name}: {error}");
            assert!(signals.lock().unwrap().is_empty(), "{name}: signalled");
        }
    }

    /// A turn that starts while the second read checks the worker's
    /// children, its last slow step, is still seen: that read ends on the
    /// session's gates and the registration, so End refuses and sends no
    /// signal.
    #[tokio::test(start_paused = true)]
    async fn a_turn_that_starts_during_the_second_read_refuses_with_no_signal() {
        type Flip = Box<dyn Fn(&AgentService, &Path) + Send + Sync>;
        let rewrite = |field: &'static str, value: serde_json::Value| -> Flip {
            Box::new(move |_: &AgentService, registry: &Path| {
                let mut record = registration(PID);
                record[field] = value.clone();
                std::fs::write(registry.join(format!("{PID}.json")), record.to_string()).unwrap();
            })
        };
        let cases: Vec<(&str, Flip, &str)> = vec![
            (
                "a desktop write",
                Box::new(|service: &AgentService, _: &Path| {
                    service
                        .desktop_write_guard(ID)
                        .arm(crate::unconfirmed::Origin::now("send"), None, None)
                        .unwrap();
                }),
                "end_process_finish_turn_first",
            ),
            (
                "an observed turn",
                Box::new(|service: &AgentService, _: &Path| {
                    let mut busy = claude_runtime::parse(
                        registration(PID).to_string().as_bytes(),
                        PID,
                        &claude_runtime::PidDomain::Mac,
                    )
                    .unwrap();
                    busy.activity = SessionState::Running;
                    service.observe_runtime(vec![], vec![(busy, ProcessState::Running)]);
                }),
                "end_process_finish_turn_first",
            ),
            (
                "a busy registration",
                rewrite("status", "busy".into()),
                "end_process_finish_turn_first",
            ),
            // Busy and idle again: still idle for long enough, but not
            // since the moment the read began with.
            (
                "idle again",
                rewrite("statusUpdatedAt", ((IDLE_SINCE + 1) * 1000).into()),
                "end_process_not_verified",
            ),
        ];
        for (name, flip, key) in cases {
            let f = fixture().await;
            let (mut deps, signals) = deps();
            let (service, registry) = (f.service.clone(), f.registry.clone());
            let reads = Arc::new(Mutex::new(0u32));
            deps.children_quiet = Arc::new(move |_| {
                let mut reads = reads.lock().unwrap();
                *reads += 1;
                // The first read passed; the second is at its children.
                if *reads == 2 {
                    flip(&service, &registry);
                }
                Some(true)
            });
            let error = f.service.end_desktop_process(ID, &deps).await.unwrap_err();
            assert!(is(&error, key), "{name}: {error}");
            assert!(signals.lock().unwrap().is_empty(), "{name}: signalled");
        }
    }

    /// The session itself: only a Claude desktop session Muster knows, and
    /// none that is at work or waits for the person.
    #[tokio::test(start_paused = true)]
    async fn the_session_gates_come_first() {
        let f = fixture().await;
        let (deps, signals) = deps();
        let error = f
            .service
            .end_desktop_process("99d21975-c3ee-410a-b515-a4929b11cc2b", &deps)
            .await
            .unwrap_err();
        assert!(matches!(error, Error::NotFound(_)), "{error}");
        let error = f
            .service
            .end_desktop_process("88d21975-c3ee-410a-b515-a4929b11cc2b", &deps)
            .await
            .unwrap_err();
        assert!(is(&error, "end_process_not_offered"), "{error}");

        // A busy worker, as the runtime observed it, makes the row busy.
        let mut busy = claude_runtime::parse(
            registration(PID).to_string().as_bytes(),
            PID,
            &claude_runtime::PidDomain::Mac,
        )
        .unwrap();
        busy.activity = SessionState::Running;
        f.service
            .observe_runtime(vec![], vec![(busy, ProcessState::Running)]);
        assert_eq!(f.service.session(ID).unwrap().state, "running");
        let error = f.service.end_desktop_process(ID, &deps).await.unwrap_err();
        assert!(is(&error, "end_process_finish_turn_first"), "{error}");

        // An unconfirmed desktop write holds it too.
        f.service.observe_runtime(vec![], vec![]);
        let guard = f.service.desktop_write_guard(ID);
        guard
            .arm(crate::unconfirmed::Origin::now("send"), None, None)
            .unwrap();
        let error = f.service.end_desktop_process(ID, &deps).await.unwrap_err();
        assert!(is(&error, "end_process_finish_turn_first"), "{error}");
        assert!(signals.lock().unwrap().is_empty());
    }
}
