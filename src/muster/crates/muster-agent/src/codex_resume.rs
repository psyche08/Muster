//! Continue a Codex thread in Muster's own `codex app-server` child while
//! the Codex app is not running and no other process has the thread open
//! (ADR 0005). [`crate::route::closed_app_route`] decides when.
//!
//! This amends archived ADR 0445 (refuse when the app is closed) and archived
//! ADR 0491 ("never resume or take ownership") for that case only. The child runs in
//! the thread's own Codex home and directory and resumes the thread with
//! the model, provider and settings Codex recorded for it; nothing is
//! overridden. It starts one turn and is stopped once that turn ends, which
//! frees the thread for the app or a CLI again. Muster never opens the app
//! and never touches a terminal. The session keeps its id: the turn lands
//! in the thread's own rollout, which the catalog already reads.
use crate::cli::runtime::process::{Owner, Process, Resumed};
use crate::{
    AgentService, Error, control_guard, receipt::Receipt, unconfirmed::Origin, viewer::is_uuid,
};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak, atomic::Ordering};

/// A thread of the Codex desktop catalog this route could continue.
#[derive(Clone, Debug)]
pub struct Thread {
    pub id: String,
    /// The session's launch origin ([`crate::launch`]); it shapes a
    /// refusal's words only.
    pub launch: &'static str,
    /// The Codex home the thread lives in: the child's `CODEX_HOME`, so it
    /// reads the same `config.toml` and model providers.
    pub home: PathBuf,
    /// The directory the thread works in; the child starts there.
    pub cwd: PathBuf,
    /// What another writer keeps open: the thread's writer lock and its
    /// rollout, plain and compressed. Some may not exist.
    pub marks: Vec<PathBuf>,
    /// The session goes through Orca ([`crate::route::ClosedApp::orca`]).
    pub orca: bool,
}

impl Thread {
    /// The marks that exist now. Codex removes a writer lock when it
    /// releases it, and compresses a finished rollout.
    pub fn present_marks(&self) -> Vec<PathBuf> {
        self.marks.iter().filter(|p| p.exists()).cloned().collect()
    }

    /// Continues the thread with `text`: starts the child, resumes the
    /// thread and starts one turn. Everything before `turn/start` is a
    /// refusal and sends nothing. A child that dies or answers anything but
    /// a started turn leaves the outcome unknown, under the session's
    /// unconfirmed-write guard, and is never asked again. `program` is the
    /// Codex CLI; `None` takes the one Muster's CLI sessions run.
    pub async fn send(
        &self,
        agent: &Arc<AgentService>,
        text: &str,
        program: Option<&Path>,
    ) -> Result<String, Error> {
        control_guard::delivery_enter(true);
        if text.trim().is_empty() {
            return Err(Error::Invalid(crate::display!(agent_errors::EMPTY_MESSAGE)));
        }
        agent.require_desktop_input(&self.id)?;
        agent.check_send_target(&self.id)?;
        if agent.resumed_turn_running(&self.id) {
            return Err(Error::Conflict(crate::route::RESUMED_TURN_RUNNING.into()));
        }
        if !self.cwd.is_dir() {
            return Err(Error::Unavailable(
                "The Codex app is not running, and this thread's working directory is no longer on this Mac, so Muster cannot continue it. Nothing was sent."
                    .into(),
            ));
        }
        let program = match program {
            Some(path) => path.to_owned(),
            None => crate::cli::runtime::program::resolve("codex").ok_or_else(|| {
                Error::Unavailable(
                    "The Codex app is not running, and no Codex CLI is installed on this Mac for Muster to continue the thread with. Nothing was sent."
                        .into(),
                )
            })?,
        };
        let guard = agent.desktop_write_guard(&self.id);
        // An earlier write that is still unconfirmed refuses before any
        // child starts.
        let admitted = guard.clone();
        control_guard::spawn_blocking(move || admitted.admit())
            .await
            .map_err(|e| Error::Unavailable(e.to_string().into()))??;
        let turn = Arc::new(Turn {
            thread: self.id.clone(),
            ended: tokio::sync::watch::channel(HashSet::new()).0,
        });
        let path = crate::cli::runtime::child_path().await;
        let home = self
            .home
            .to_str()
            .ok_or_else(|| Error::Unavailable("The Codex home is not UTF-8".into()))?;
        let cwd = self
            .cwd
            .to_str()
            .ok_or_else(|| Error::Unavailable("The thread's directory is not UTF-8".into()))?;
        let owner: Weak<dyn Owner> = Arc::downgrade(&turn) as Weak<dyn Owner>;
        let process = Process::spawn(
            &program,
            &["app-server".into(), "--listen".into(), "stdio://".into()],
            cwd,
            false,
            owner,
            self.id.clone(),
            path.as_deref(),
            &[("CODEX_HOME".into(), home.into())],
            None,
        )?;
        // Any return before the turn is acknowledged stops the child.
        let mut child = Child(Some(process.clone()));
        process
            .request(
                "initialize",
                json!({
                    "clientInfo": {"name":"muster","title":"Muster","version":env!("CARGO_PKG_VERSION")},
                    "capabilities": {"experimentalApi":true}
                }),
            )
            .await?;
        process
            .write(json!({"method":"initialized","params":{}}))
            .await?;
        // Only the thread: its cwd, model, provider, approval policy and
        // sandbox stay as Codex recorded them, and its turns stay on disk.
        let reply = match process
            .resume_thread(json!({"threadId": self.id, "excludeTurns": true}), &self.id)
            .await?
        {
            Resumed::Thread(reply) => reply,
            Resumed::OtherWriter => {
                return Err(Error::Unavailable(
                    crate::route::thread_held(crate::codex::PROVIDER.as_str(), self.launch)
                        .unwrap_or_default()
                        .into(),
                ));
            }
            Resumed::NoRollout => {
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::CODEX_HISTORY_MISSING
                )));
            }
            Resumed::Refused => {
                return Err(Error::Conflict(crate::display!(
                    agent_errors::CODEX_RESUME_REFUSED
                )));
            }
        };
        if reply["thread"]["id"] != self.id.as_str() {
            return Err(Error::Conflict(crate::display!(
                agent_errors::CODEX_RESUMED_DIFFERENT_THREAD
            )));
        }
        let receipt = self.receipt(agent, &reply, text).await?;
        control_guard::check()?;
        let origin = Origin::now("send");
        guard.arm(origin.clone(), Some(receipt), None)?;
        control_guard::delivery_attempt();
        let started = process
            .request(
                "turn/start",
                json!({"threadId": self.id, "input": [{"type":"text","text":text}]}),
            )
            .await;
        let started = started.ok().and_then(|v| {
            let id = v["turn"]["id"]
                .as_str()
                .filter(|id| is_uuid(id))?
                .to_owned();
            matches!(
                v["turn"]["status"].as_str(),
                Some("inProgress" | "completed")
            )
            .then_some(id)
        });
        let Some(started) = started.filter(|_| guard.confirm_app_server(&origin)) else {
            return Err(Error::UnknownOutcome(crate::display!(
                agent_errors::CLI_OPERATION_HAS_NO_VERIFIED_RECEIPT
            )));
        };
        log::info!(
            "Codex thread {} continued in Muster's app-server child while the app is closed",
            &self.id[..8]
        );
        child.0 = None;
        agent.watch_resumed_turn(&self.id, process, turn, started);
        Ok(self.id.clone())
    }

    /// Tails the rollout the child writes. A compressed rollout is written
    /// out plain on resume, so Codex's own path wins over the catalog's.
    async fn receipt(
        &self,
        agent: &Arc<AgentService>,
        reply: &Value,
        text: &str,
    ) -> Result<Receipt, Error> {
        let written = reply["thread"]["path"]
            .as_str()
            .map(PathBuf::from)
            .filter(|path| path.starts_with(&self.home) && path.is_file());
        let source = agent.send_receipt_source(&self.id);
        let text = text.to_owned();
        control_guard::spawn_blocking(move || match written {
            Some(path) => Receipt::new(&path, crate::codex::PROVIDER, &text).map_err(|e| {
                Error::Unavailable(crate::display!(
                    agent_errors::SEND_RECEIPT_UNOBSERVABLE,
                    e = e
                ))
            }),
            None => source(&text),
        })
        .await
        .map_err(|e| Error::Unavailable(e.to_string().into()))?
    }
}

/// Stops a child that never got a turn to run.
struct Child(Option<Arc<Process>>);
impl Drop for Child {
    fn drop(&mut self) {
        if let Some(process) = self.0.take() {
            process.stop();
        }
    }
}

/// The one turn a child runs: the replies it needs and when it ended.
struct Turn {
    thread: String,
    /// The thread's turns that completed.
    ended: tokio::sync::watch::Sender<HashSet<String>>,
}

impl Owner for Turn {
    fn event(&self, _: &str, _: &str, frame: &Value) -> Result<Option<Value>, Error> {
        let method = frame["method"].as_str().unwrap_or_default();
        if frame.get("id").is_some() && !method.is_empty() {
            return Ok(Some(decline(frame, method)));
        }
        if method == "turn/completed"
            && frame["params"]["threadId"] == self.thread.as_str()
            && let Some(turn) = frame["params"]["turn"]["id"].as_str()
        {
            self.ended.send_modify(|ended| {
                ended.insert(turn.to_owned());
            });
        }
        Ok(None)
    }
    fn exited(&self, _: &str, _: &str) {}
}

/// Nobody watches a continued turn's prompts, so every request the child
/// makes is declined: the turn goes on, and nothing is granted that no
/// person granted (ADR 0005).
fn decline(frame: &Value, method: &str) -> Value {
    let result = match method {
        "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
            json!({"decision":"decline"})
        }
        "item/permissions/requestApproval" => json!({"permissions":{},"scope":"turn"}),
        "mcpServer/elicitation/request" => json!({"action":"decline"}),
        _ => {
            return json!({"id":frame["id"],"error":{"code":-32601,"message":format!("Muster does not support {method}")}});
        }
    };
    json!({"id":frame["id"],"result":result})
}

impl AgentService {
    /// The Codex desktop thread `id`, when it is one Muster could continue
    /// in its own child: a writable Code thread of the Codex catalog in the
    /// configured Codex home, or one Orca routes. `None` for anything else,
    /// which keeps its route.
    pub fn closed_app_thread(&self, id: &str) -> Option<Thread> {
        if !is_uuid(id) {
            return None;
        }
        let (d, orca) = {
            let inner = self.inner.lock().unwrap();
            let d = inner.catalog.get(id).cloned()?;
            // Orca's homes and terminals, and a thread Orca may own.
            let orca = inner.desktop_excluded(&self.config, &d);
            (d, orca)
        };
        if d.provider != crate::codex::PROVIDER || d.archived || d.hidden || d.id != id {
            return None;
        }
        let session = self.session(id)?;
        if session.mode != "code" || session.read_only {
            return None;
        }
        let orca = orca || self.driven_by_plugin(id);
        let home = self.config.codex_home.clone()?;
        let rollout = if crate::codex_history::is(&d) {
            crate::codex_history::receipt_rollout(&d)
        } else {
            Some(d.path.clone())
        };
        let rollout = match rollout {
            Some(path) if path.starts_with(&home) => path,
            // Orca's homes keep Orca's route; a thread whose rollout cannot
            // be found is not continued.
            _ if orca => d.path.clone(),
            _ => return None,
        };
        let plain = match rollout.to_str().and_then(|p| p.strip_suffix(".zst")) {
            Some(plain) => PathBuf::from(plain),
            None => rollout.clone(),
        };
        let mut packed = plain.clone().into_os_string();
        packed.push(".zst");
        let marks = vec![
            home.join("thread-writer-locks").join(format!("{id}.lock")),
            plain,
            PathBuf::from(packed),
        ];
        Some(Thread {
            id: id.to_owned(),
            launch: d.launch,
            cwd: d.meta.cwd.clone(),
            home,
            marks,
            orca,
        })
    }

    /// Whether Muster's own child still runs a turn it continued in `id`.
    pub fn resumed_turn_running(&self, id: &str) -> bool {
        self.resumed_turns
            .lock()
            .unwrap()
            .get(id)
            .is_some_and(|p| !p.dead.load(Ordering::Acquire))
    }

    /// Turns Muster continued in its own children that are still running.
    pub(crate) fn resumed_turns_running(&self) -> usize {
        self.resumed_turns
            .lock()
            .unwrap()
            .values()
            .filter(|p| !p.dead.load(Ordering::Acquire))
            .count()
    }

    /// Keeps the child until `started` ends, then stops it, which releases
    /// the thread. A child that exits first ends the wait too.
    fn watch_resumed_turn(
        self: &Arc<Self>,
        id: &str,
        process: Arc<Process>,
        turn: Arc<Turn>,
        started: String,
    ) {
        self.resumed_turns
            .lock()
            .unwrap()
            .insert(id.to_owned(), process.clone());
        let agent = Arc::downgrade(self);
        let id = id.to_owned();
        tokio::spawn(async move {
            let mut ended = turn.ended.subscribe();
            tokio::select! {
                _ = ended.wait_for(|turns| turns.contains(&started)) => {}
                _ = process.ended() => {}
            }
            process.stop();
            process.ended().await;
            drop(turn);
            if let Some(agent) = agent.upgrade() {
                let mut running = agent.resumed_turns.lock().unwrap();
                if running.get(&id).is_some_and(|p| Arc::ptr_eq(p, &process)) {
                    running.remove(&id);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const ID: &str = "00000000-1234-4567-89ab-000000000001";

    fn program() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex-resume.py")
    }

    /// A Codex home with one Code thread of the desktop catalog that works
    /// in its own directory, and the fixture's scenario.
    async fn fixture(mode: &str) -> (tempfile::TempDir, Arc<AgentService>, Thread) {
        let home = tempfile::Builder::new()
            .prefix("resume")
            .tempdir_in("/tmp")
            .unwrap();
        let folder = home.path().join("sessions/2026/09/24");
        std::fs::create_dir_all(&folder).unwrap();
        let work = home.path().join("work");
        std::fs::create_dir(&work).unwrap();
        let file = folder.join(format!("rollout-2026-09-24T10-00-00-{ID}.jsonl"));
        let meta = json!({"type":"session_meta","payload":{"id":ID,"cwd":work,"originator":"Codex Desktop","source":"vscode"}});
        std::fs::write(&file, format!("{meta}\n")).unwrap();
        std::fs::write(home.path().join("resume-mode"), mode).unwrap();
        let agent = AgentService::start(crate::AgentConfig {
            codex_home: Some(home.path().to_owned()),
            claude_home: None,
            deepseek_home: None,
            orca: Default::default(),
            claude_desktop: None,
            orca_claude_home: None,
            ..Default::default()
        });
        agent.rescan().await;
        let thread = agent.closed_app_thread(ID).unwrap();
        (home, agent, thread)
    }

    fn requests(home: &Path) -> Vec<Value> {
        std::fs::read_to_string(home.join("resume-requests.jsonl"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn sent(home: &Path, method: &str) -> Vec<Value> {
        requests(home)
            .into_iter()
            .filter(|r| r["method"] == method)
            .collect()
    }

    async fn settled(agent: &AgentService) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while agent.resumed_turn_running(ID) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    }

    /// The thread is found in the configured Codex home, with what another
    /// writer would keep open.
    #[tokio::test]
    async fn a_desktop_thread_names_its_home_directory_and_marks() {
        let (home, agent, thread) = fixture("").await;
        assert_eq!(thread.home, home.path());
        assert_eq!(thread.cwd, home.path().join("work"));
        assert!(!thread.orca);
        let rollout = home.path().join(format!(
            "sessions/2026/09/24/rollout-2026-09-24T10-00-00-{ID}.jsonl"
        ));
        assert_eq!(
            thread.marks,
            vec![
                home.path().join(format!("thread-writer-locks/{ID}.lock")),
                rollout.clone(),
                PathBuf::from(format!("{}.zst", rollout.display())),
            ]
        );
        assert_eq!(thread.present_marks(), vec![rollout]);
        assert!(agent.closed_app_thread("not-a-thread").is_none());
    }

    /// The owner's case (ADR 0005): the child runs in the thread's own
    /// Codex home and directory, resumes the thread without overriding
    /// anything Codex recorded, starts one turn, declines what it asks, and
    /// lets the thread go once the turn ends.
    #[tokio::test]
    async fn continues_the_thread_in_its_own_child_and_releases_it() {
        let (home, agent, thread) = fixture("").await;
        let delivery = control_guard::Delivery::default();
        let sent_id = delivery
            .scope(thread.send(&agent, "continue here", Some(&program())))
            .await
            .unwrap();
        assert_eq!(sent_id, ID);
        assert!(!delivery.not_started());
        // Confirmed by Codex's started turn: no unconfirmed write is left.
        assert!(agent.pending_desktop_write(ID).is_none());
        settled(&agent).await;
        assert_eq!(agent.cli_turns_running(), 0);
        let log = requests(home.path());
        let cwd = Path::new(log[0]["cwd"].as_str().unwrap()).canonicalize();
        assert_eq!(cwd.unwrap(), thread.cwd.canonicalize().unwrap());
        assert_eq!(log[0]["codex_home"], home.path().to_str().unwrap());
        assert_eq!(
            sent(home.path(), "thread/resume")[0]["params"],
            json!({"threadId":ID,"excludeTurns":true})
        );
        let turns = sent(home.path(), "turn/start");
        assert_eq!(turns.len(), 1);
        assert_eq!(
            turns[0]["params"],
            json!({"threadId":ID,"input":[{"type":"text","text":"continue here"}]})
        );
        let answer = |id: i64| log.iter().find(|r| r["id"] == id).unwrap().clone();
        assert_eq!(answer(900)["result"], json!({"decision":"decline"}));
        assert_eq!(answer(901)["error"]["code"], -32601);
        // Stopped after the turn: the writer lock is gone.
        tokio::time::timeout(Duration::from_secs(5), async {
            while !log_has_exit(home.path()) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(thread.present_marks().len(), 1);
        assert!(agent.desktop_write_guard(ID).admit().is_ok());
    }

    fn log_has_exit(home: &Path) -> bool {
        requests(home).iter().any(|r| r["exit"] == true)
    }

    /// Codex itself refuses a thread another writer holds: the refusal
    /// says so, nothing was sent, and the child is stopped.
    #[tokio::test]
    async fn a_thread_codex_says_is_held_is_refused_before_anything_is_sent() {
        let (home, agent, thread) = fixture("held").await;
        let delivery = control_guard::Delivery::default();
        let result = delivery
            .scope(thread.send(&agent, "continue here", Some(&program())))
            .await;
        let Err(Error::Unavailable(words)) = result else {
            panic!("{result:?}");
        };
        assert_eq!(
            words.to_string(),
            crate::route::thread_held("codex", thread.launch).unwrap()
        );
        assert!(delivery.not_started());
        assert!(sent(home.path(), "turn/start").is_empty());
        assert!(!agent.resumed_turn_running(ID));
        assert!(agent.desktop_write_guard(ID).admit().is_ok());
    }

    /// A child that dies after `turn/start`, or answers it with anything
    /// but a started turn, leaves the outcome unknown: the write stays
    /// unconfirmed, the next prompt is refused, and nothing is resent.
    #[tokio::test]
    async fn a_lost_or_refused_turn_is_unknown_and_never_resent() {
        for mode in ["vanish", "refuse-turn"] {
            let (home, agent, thread) = fixture(mode).await;
            let delivery = control_guard::Delivery::default();
            delivery.set_operation("fixture-op");
            let result = delivery
                .scope(thread.send(&agent, "continue here", Some(&program())))
                .await;
            assert!(
                matches!(result, Err(Error::UnknownOutcome(_))),
                "{mode}: {result:?}"
            );
            assert!(!delivery.not_started(), "{mode}");
            assert!(!agent.resumed_turn_running(ID), "{mode}");
            let again = control_guard::Delivery::default()
                .scope(thread.send(&agent, "continue here", Some(&program())))
                .await;
            assert!(
                matches!(again, Err(Error::Unconfirmed { .. })),
                "{mode}: {again:?}"
            );
            assert_eq!(sent(home.path(), "turn/start").len(), 1, "{mode}");
            assert_eq!(sent(home.path(), "thread/resume").len(), 1, "{mode}");
        }
    }

    /// While Muster's own child still runs a turn of the thread, another
    /// prompt waits for it, and the daemon counts the turn as running.
    #[tokio::test]
    async fn a_running_turn_holds_the_next_prompt_and_counts_as_running() {
        let (home, agent, thread) = fixture("linger").await;
        control_guard::Delivery::default()
            .scope(thread.send(&agent, "continue here", Some(&program())))
            .await
            .unwrap();
        assert!(agent.resumed_turn_running(ID));
        assert_eq!(agent.cli_turns_running(), 1);
        let again = control_guard::Delivery::default()
            .scope(thread.send(&agent, "and more", Some(&program())))
            .await;
        let Err(Error::Conflict(words)) = again else {
            panic!("{again:?}");
        };
        assert_eq!(words.to_string(), crate::route::RESUMED_TURN_RUNNING);
        assert_eq!(sent(home.path(), "turn/start").len(), 1);
        // Another thread's completion does not end it; stopping the child
        // does.
        agent.resumed_turns.lock().unwrap().get(ID).unwrap().stop();
        settled(&agent).await;
        assert_eq!(agent.cli_turns_running(), 0);
    }
}
