//! The next message a provider's composer suggests after a completed turn.
//!
//! The Codex and Claude desktop apps show a predicted next user message as
//! ghost text in an empty composer but keep it in memory only: it is not in
//! the transcript, the app's stores or the Accessibility tree (ADR 0010). The
//! service therefore asks for its own, the way the apps do, in a temporary
//! fork it never persists:
//!
//! - Codex: a short-lived `codex app-server` forks the thread (by rollout
//!   path, or by id for a paginated thread) as an ephemeral, read-only
//!   thread and runs one turn that answers `{"suggestion": …}`. The source
//!   thread is not resumed (the app holds its writer), and the process exits
//!   once the turn has completed.
//! - Claude: `claude --print --resume <id> --fork-session
//!   --no-session-persistence` with no tools answers the same JSON.
//!
//! Sessions Muster runs itself (`cli:`) get theirs from the CLI it already
//! owns instead: Codex `thread/sample`, Claude `--prompt-suggestions`.
//!
//! On a Mac, musterd wraps this predictor: for a Claude Desktop session
//! already on screen of an unlocked, unattended Mac it reads the app's own
//! ghost text with one Tab first, and forks only when that gives nothing
//! (ADR 0007).

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout};

/// One suggestion request: the completed turn of a session it follows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// The provider the session belongs to (`codex`, `claude`).
    pub provider: String,
    pub thread: String,
    pub turn: String,
    /// The rollout a Codex fork reads; `None` forks the thread by id (a
    /// paginated Codex thread, whose catalog path is the shared history
    /// database, and every Claude session).
    pub rollout: Option<PathBuf>,
    /// The session's working directory (Claude resumes from it).
    pub cwd: PathBuf,
    /// The size of the session's transcript: a Claude fork of one over
    /// [`MAX_CLAUDE_TRANSCRIPT`] is not started.
    pub transcript_bytes: u64,
}

/// Why no suggestion could be asked for or read. Display only (ADR 0010):
/// `composer_suggestion_state` shows it as `unavailable:<class>`.
pub type Failure = &'static str;

/// Produces the suggestion that follows a completed turn.
#[async_trait::async_trait]
pub trait Predictor: Send + Sync {
    /// The suggested next user message; `Ok(None)` when the provider had
    /// none, `Err` with a failure class when it could not be asked.
    async fn predict(&self, request: Request) -> Result<Option<String>, Failure>;
}

/// The newest turn marker of a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Turn {
    /// The newest turn completed, by turn id.
    Completed(String),
    /// Running, aborted, or no marker in the scanned tail.
    Other,
}

/// How far back from its end a transcript is scanned for the newest marker.
pub(crate) const TAIL: u64 = 4 * 1024 * 1024;

/// The newest `task_started` / `task_complete` / `turn_aborted` record.
pub(crate) fn latest_turn(rollout: &Path) -> Turn {
    crate::recency::last_record_within(rollout, TAIL, |record| {
        if record["type"] != "event_msg" {
            return None;
        }
        let payload = &record["payload"];
        match payload["type"].as_str()? {
            "task_complete" => Some(match payload["turn_id"].as_str() {
                Some(turn) if !turn.is_empty() => Turn::Completed(turn.to_owned()),
                _ => Turn::Other,
            }),
            "task_started" | "turn_aborted" => Some(Turn::Other),
            _ => None,
        }
    })
    .ok()
    .flatten()
    .unwrap_or(Turn::Other)
}

/// The newest turn of a catalog session, by the provider's own record.
pub(crate) fn session_turn(d: &crate::Discovered) -> Turn {
    if crate::codex_history::is(d) {
        // A paginated thread's turns are rows of the shared history; a
        // store without them falls back to the thread's own rollout.
        return match crate::codex_history::latest_turn(d) {
            Some((turn, status)) if status == "completed" => Turn::Completed(turn),
            Some(_) => Turn::Other,
            None => crate::codex_history::receipt_rollout(d)
                .filter(|path| path.extension().is_some_and(|e| e == "jsonl"))
                .map_or(Turn::Other, |path| latest_turn(&path)),
        };
    }
    if d.provider == crate::codex::PROVIDER {
        return latest_turn(&d.path);
    }
    match crate::recency::completed_turn(&d.path, d.provider, TAIL) {
        Some(turn) => Turn::Completed(turn),
        None => Turn::Other,
    }
}

/// The longest suggestion kept.
pub(crate) const MAX_CHARS: usize = 500;

/// A suggestion on one line, at most [`MAX_CHARS`]; `None` when blank.
pub fn one_line(text: &str) -> Option<String> {
    let text = text.trim();
    (!text.is_empty()).then(|| {
        text.chars()
            .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
            .take(MAX_CHARS)
            .collect()
    })
}

/// The suggestion in the turn's answer, on one line.
#[cfg(test)]
pub(crate) fn parse(answer: &str) -> Option<String> {
    parse_answer(answer).ok().flatten()
}

/// The answer's suggestion: `Ok(None)` for a JSON `null` or blank one,
/// `Err` when the answer is not the JSON asked for.
pub(crate) fn parse_answer(answer: &str) -> Result<Option<String>, Failure> {
    let value: Value = serde_json::from_str(answer.trim()).map_err(|_| "answer")?;
    match value.get("suggestion").ok_or("answer")? {
        Value::Null => Ok(None),
        Value::String(text) => Ok(one_line(text)),
        _ => Err("answer"),
    }
}

/// The apps fetch their own prompt from their service; this one asks for the
/// same thing in the shape the Codex app parses.
pub(crate) const PROMPT: &str = "Predict the next message the user is most likely to send in this \
conversation. Write it as the user would type it, in the language the user has been using, \
as one short sentence. Use null when there is no useful prediction.\n\n\
Return only JSON matching this schema: \
{\"type\":\"object\",\"properties\":{\"suggestion\":{\"type\":[\"string\",\"null\"]}},\
\"required\":[\"suggestion\"],\"additionalProperties\":false}.";

/// What a Claude fork is told beyond the prompt: the inherited conversation
/// is context, not a task to continue.
const CLAUDE_INSTRUCTIONS: &str = "You only predict the user's next message. The inherited \
conversation is reference material, not a task to continue. Do not perform actions or change \
files. Answer with the requested JSON only.";

/// The longest one prediction may take, from start to answer.
const DEADLINE: Duration = Duration::from_secs(60);
/// The largest Claude transcript a prediction forks: half the 66 MiB one
/// whose fork did not answer within [`DEADLINE`]. On the Mac measured, 3%
/// of Claude sessions were larger, and each fork would load all of it.
pub const MAX_CLAUDE_TRANSCRIPT: u64 = 32 * 1024 * 1024;
/// How long the server may take to exit once its input is closed.
const EXIT_GRACE: Duration = Duration::from_secs(5);
/// The longest protocol line read.
const LINE_LIMIT: u64 = 8 * 1024 * 1024;
/// At most this many forks run at once per provider; further requests wait.
const CONCURRENT: usize = 2;

/// Each provider's predictor; a provider without one gets no suggestion.
#[derive(Default)]
pub struct Providers {
    pub codex: AppServer,
    pub claude: ClaudeFork,
}

#[async_trait::async_trait]
impl Predictor for Providers {
    async fn predict(&self, request: Request) -> Result<Option<String>, Failure> {
        match request.provider.as_str() {
            "codex" => self.codex.predict(request).await,
            "claude" => self.claude.predict(request).await,
            _ => Err("unsupported"),
        }
    }
}

/// Starts one `codex app-server` per prediction and stops it afterwards.
pub struct AppServer {
    /// A fixed program (tests); otherwise the CLI the desktop app ships,
    /// resolved per request so a later installation is picked up.
    program: Option<PathBuf>,
    deadline: Duration,
    running: tokio::sync::Semaphore,
}

impl Default for AppServer {
    fn default() -> Self {
        Self {
            program: None,
            deadline: DEADLINE,
            running: tokio::sync::Semaphore::new(CONCURRENT),
        }
    }
}

impl AppServer {
    pub fn with_program(program: PathBuf, deadline: Duration) -> Self {
        Self {
            program: Some(program),
            deadline,
            ..Self::default()
        }
    }
}

#[async_trait::async_trait]
impl Predictor for AppServer {
    async fn predict(&self, request: Request) -> Result<Option<String>, Failure> {
        let _running = self.running.acquire().await.map_err(|_| "stopped")?;
        let program = self
            .program
            .clone()
            .or_else(|| crate::cli::runtime::program::resolve("codex"))
            .ok_or("cli-missing")?;
        let mut child = spawn(&program).map_err(|_| "spawn")?;
        let session = Session::from_child(&mut child).ok_or("spawn")?;
        // The session owns the server's input: dropping it, finished or timed
        // out, is the end of input the server exits on.
        let outcome = tokio::time::timeout(
            self.deadline,
            fork_turn(
                session,
                &request.thread,
                request.rollout.as_deref(),
                Some(&request.turn),
                PROMPT,
            ),
        )
        .await;
        stop(&mut child).await;
        match outcome {
            Ok(Ok(text)) => parse_answer(&text),
            Ok(Err(error)) => {
                log::debug!("codex prediction for {}: {error}", request.thread);
                Err(failed_request(&error))
            }
            Err(_) => Err("timeout"),
        }
    }
}

/// Which request of a fork failed, `fork` or `turn`: `fork_turn` names the
/// failed request, and the fork checks that follow it say "Codex did not …".
fn failed_request(error: &str) -> &'static str {
    if error.starts_with("thread/fork") || error.starts_with("Codex did not") {
        "fork"
    } else {
        "turn"
    }
}

/// Runs one non-persisted Claude Code fork per prediction.
pub struct ClaudeFork {
    /// A fixed program (tests); otherwise the native `claude` CLI.
    program: Option<PathBuf>,
    deadline: Duration,
    running: tokio::sync::Semaphore,
}

impl Default for ClaudeFork {
    fn default() -> Self {
        Self {
            program: None,
            deadline: DEADLINE,
            running: tokio::sync::Semaphore::new(CONCURRENT),
        }
    }
}

impl ClaudeFork {
    pub fn with_program(program: PathBuf, deadline: Duration) -> Self {
        Self {
            program: Some(program),
            deadline,
            ..Self::default()
        }
    }
}

#[async_trait::async_trait]
impl Predictor for ClaudeFork {
    async fn predict(&self, request: Request) -> Result<Option<String>, Failure> {
        use crate::side_chat::NoAnswer;
        // Neither starts a fork: Claude resumes a session only in its own
        // folder, and a transcript this long does not load in time.
        if request.transcript_bytes > MAX_CLAUDE_TRANSCRIPT {
            return Err("too-large");
        }
        if crate::side_chat::folder_gone(&request.cwd) {
            return Err("cwd-missing");
        }
        let _running = self.running.acquire().await.map_err(|_| "stopped")?;
        let program = self
            .program
            .clone()
            .or_else(|| crate::cli::runtime::program::resolve("claude"))
            .ok_or("cli-missing")?;
        let answer = crate::side_chat::claude_fork(
            &program,
            &request.thread,
            &request.cwd,
            PROMPT,
            CLAUDE_INSTRUCTIONS,
            self.deadline,
        )
        .await
        .map_err(|why| {
            // Only an exit's stderr line says why; keep it where a diagnosis
            // reads. The service logs the class of every failure.
            if matches!(why, NoAnswer::Exit { .. }) {
                log::info!("claude prediction for {}: {why}", request.thread);
            } else {
                log::debug!("claude prediction for {}: {why}", request.thread);
            }
            match why {
                NoAnswer::Timeout(_) => "timeout",
                NoAnswer::CwdMissing => "cwd-missing",
                NoAnswer::Spawn(_) => "spawn",
                _ => "fork",
            }
        })?;
        parse_answer(&answer)
    }
}

fn spawn(program: &Path) -> std::io::Result<Child> {
    let mut command = tokio::process::Command::new(program);
    // A prediction uses no tools: start none of the configured MCP servers.
    command
        .args(["app-server", "-c", "mcp_servers={}"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    command.spawn()
}

/// Waits for the server to exit after its input closed; one that lingers is
/// killed with its process group, so nothing it started outlives it.
async fn stop(child: &mut Child) {
    if tokio::time::timeout(EXIT_GRACE, child.wait()).await.is_ok() {
        return;
    }
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // SAFETY: signals the process group this still-running child leads.
        unsafe {
            libc::killpg(pid as libc::pid_t, libc::SIGKILL);
        }
    }
    let _ = child.kill().await;
}

/// The same bounded transport serves explicit side questions. No desktop
/// writer is resumed. A paginated source is identified by UUID, not a DB path.
pub(crate) async fn side_answer(
    program: &Path,
    thread: &str,
    rollout: Option<&Path>,
    prompt: &str,
) -> Result<String, crate::side_chat::NoAnswer> {
    use crate::side_chat::NoAnswer;
    let mut child = spawn(program).map_err(|e| NoAnswer::Spawn(e.kind()))?;
    let session =
        Session::from_child(&mut child).ok_or(NoAnswer::Spawn(std::io::ErrorKind::Other))?;
    let outcome =
        tokio::time::timeout(DEADLINE, fork_turn(session, thread, rollout, None, prompt)).await;
    stop(&mut child).await;
    match outcome {
        Ok(Ok(answer)) => Ok(answer),
        // The class only: the app-server's error text may quote the thread.
        Ok(Err(error)) => Err(NoAnswer::Request(failed_request(&error))),
        Err(_) => Err(NoAnswer::Timeout(DEADLINE)),
    }
}

async fn fork_turn(
    mut session: Session,
    thread: &str,
    rollout: Option<&Path>,
    prediction_turn: Option<&str>,
    prompt: &str,
) -> Result<String, String> {
    session
        .call(
            "initialize",
            json!({
                "clientInfo": {"name": "muster", "title": "Muster", "version": env!("CARGO_PKG_VERSION")},
                "capabilities": {"experimentalApi": true},
            }),
        )
        .await?;
    session
        .send(json!({"jsonrpc": "2.0", "method": "initialized"}))
        .await?;
    // A fork of the rollout file, not of the loaded thread: the desktop app
    // holds that thread's writer.
    let mut params = json!({
        "threadId": thread, "ephemeral": true, "excludeTurns": true,
        "approvalPolicy": "never", "permissions": ":read-only", "runtimeWorkspaceRoots": [],
        "config": {"features.enable_fanout": false, "features.multi_agent": false,
                   "features.multi_agent_v2": false, "web_search": "disabled"}
    });
    if let Some(path) = rollout {
        params["path"] = json!(path);
    }
    if let Some(turn) = prediction_turn {
        params["threadSource"] = json!("composer_predictions");
        // The fork ends at the turn the suggestion follows, even if the app
        // started another one meanwhile.
        params["lastTurnId"] = json!(turn);
    } else {
        params["developerInstructions"] = json!(crate::side_chat::INSTRUCTIONS);
        params["config"]["features.apps"] = json!(false);
        params["config"]["features.plugins"] = json!(false);
        params["config"]["features.hooks"] = json!(false);
    }
    let result = session.call("thread/fork", params).await?;
    let fork = result["thread"]["id"]
        .as_str()
        .filter(|id| !id.is_empty() && *id != thread)
        .ok_or("Codex did not return a distinct fork")?;
    if result["thread"]["ephemeral"] != true {
        return Err("Codex did not confirm a temporary fork".into());
    }
    session.fork = Some(fork.to_owned());
    let mut start = json!({
        "threadId": fork, "input": [{"type":"text", "text":prompt, "text_elements":[]}],
        "effort":"low", "approvalPolicy":"never", "permissions":":read-only"
    });
    if let Some(turn) = prediction_turn {
        start["turnTrigger"] = json!("composer_predictions");
        start["responsesapiClientMetadata"] = json!({
            "prediction_source_thread_id":thread, "prediction_source_turn_id":turn,
            "prediction_trigger":"live"
        });
    }
    session.call("turn/start", start).await?;
    while session.status.is_none() {
        let message = session.read().await?;
        session.observe(message).await?;
    }
    match session.status.as_deref() {
        Some("completed") => session.answer.ok_or_else(|| "No answer from Codex".into()),
        status => Err(format!("fork turn ended {status:?}")),
    }
}

/// One app-server connection over its standard input and output.
struct Session {
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next: u64,
    /// The forked thread, once known; what follows is read for it only.
    fork: Option<String>,
    /// The fork's last completed agent message.
    answer: Option<String>,
    /// The fork's turn status once it completed.
    status: Option<String>,
}

impl Session {
    fn from_child(child: &mut Child) -> Option<Self> {
        Some(Self {
            stdin: child.stdin.take()?,
            stdout: BufReader::new(child.stdout.take()?),
            next: 0,
            fork: None,
            answer: None,
            status: None,
        })
    }
    async fn send(&mut self, message: Value) -> Result<(), String> {
        let mut line = serde_json::to_vec(&message).map_err(|e| e.to_string())?;
        line.push(b'\n');
        self.stdin
            .write_all(&line)
            .await
            .map_err(|e| e.to_string())?;
        self.stdin.flush().await.map_err(|e| e.to_string())
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await?;
        loop {
            let message = self.read().await?;
            if message.get("method").is_none() && message["id"] == id {
                if let Some(error) = message.get("error") {
                    return Err(format!("{method}: {error}"));
                }
                return Ok(message["result"].clone());
            }
            self.observe(message).await?;
        }
    }

    async fn read(&mut self) -> Result<Value, String> {
        let mut line = Vec::new();
        loop {
            line.clear();
            let read = (&mut self.stdout)
                .take(LINE_LIMIT)
                .read_until(b'\n', &mut line)
                .await
                .map_err(|e| e.to_string())?;
            if read == 0 {
                return Err("app-server closed its output".into());
            }
            if read as u64 == LINE_LIMIT && !line.ends_with(b"\n") {
                return Err("app-server line too long".into());
            }
            if let Ok(value) = serde_json::from_slice(&line) {
                return Ok(value);
            }
        }
    }

    /// Notes the fork's answer and completion; declines every request the
    /// server makes, since a read-only prediction approves nothing.
    async fn observe(&mut self, message: Value) -> Result<(), String> {
        let Some(method) = message["method"].as_str() else {
            return Ok(());
        };
        if let Some(id) = message.get("id") {
            return self
                .send(json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "error": {"code": -32601, "message": "not supported by this client"},
                }))
                .await;
        }
        let params = &message["params"];
        if self.fork.is_none() || params["threadId"].as_str() != self.fork.as_deref() {
            return Ok(());
        }
        match method {
            "item/completed" if params["item"]["type"] == "agentMessage" => {
                self.answer = params["item"]["text"].as_str().map(str::to_owned);
            }
            "turn/completed" => {
                self.status = Some(
                    params["turn"]["status"]
                        .as_str()
                        .unwrap_or("unknown")
                        .to_owned(),
                );
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_suggestion_on_one_line() {
        assert_eq!(
            parse(r#" {"suggestion":"  Commit it\nand install  "} "#).as_deref(),
            Some("Commit it and install")
        );
        assert_eq!(parse(r#"{"suggestion":null}"#), None);
        assert_eq!(parse(r#"{"suggestion":"   "}"#), None);
        assert_eq!(parse("not json"), None);
        assert_eq!(parse(r#"{"other":"x"}"#), None);
        assert_eq!(parse_answer(r#"{"suggestion":null}"#), Ok(None));
        assert_eq!(parse_answer("not json"), Err("answer"));
        assert_eq!(parse_answer(r#"{"suggestion":3}"#), Err("answer"));
        let long = format!(r#"{{"suggestion":"{}"}}"#, "字".repeat(MAX_CHARS + 20));
        assert_eq!(parse(&long).unwrap().chars().count(), MAX_CHARS);
    }

    fn rollout(lines: &[&str]) -> tempfile::NamedTempFile {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        for line in lines {
            std::io::Write::write_all(&mut file, format!("{line}\n").as_bytes()).unwrap();
        }
        file
    }

    #[test]
    fn the_newest_turn_marker_decides() {
        let started = r#"{"type":"event_msg","payload":{"type":"task_started","turn_id":"t2"}}"#;
        let complete = r#"{"type":"event_msg","payload":{"type":"task_complete","turn_id":"t1"}}"#;
        let aborted = r#"{"type":"event_msg","payload":{"type":"turn_aborted","turn_id":"t1"}}"#;
        let settings = r#"{"type":"event_msg","payload":{"type":"thread_settings_applied"}}"#;
        let meta = r#"{"type":"session_meta","payload":{"id":"s"}}"#;
        assert_eq!(
            latest_turn(rollout(&[meta, complete, settings]).path()),
            Turn::Completed("t1".into())
        );
        assert_eq!(
            latest_turn(rollout(&[meta, complete, started]).path()),
            Turn::Other
        );
        assert_eq!(latest_turn(rollout(&[meta, aborted]).path()), Turn::Other);
        assert_eq!(latest_turn(rollout(&[meta]).path()), Turn::Other);
        assert_eq!(
            latest_turn(Path::new("/nonexistent/rollout.jsonl")),
            Turn::Other
        );
    }

    /// The fake app-server: the script itself, or on Windows, which starts no
    /// script by its first line, the `.cmd` beside it.
    fn app_server(deadline: Duration) -> AppServer {
        let name = if cfg!(windows) {
            "codex-app-server.cmd"
        } else {
            "codex-app-server.py"
        };
        let program = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name);
        AppServer::with_program(program, deadline)
    }

    fn request() -> Request {
        Request {
            provider: "codex".into(),
            thread: "source-thread".into(),
            turn: "turn-1".into(),
            rollout: Some("/tmp/rollout.jsonl".into()),
            cwd: "/tmp".into(),
            transcript_bytes: 0,
        }
    }

    #[tokio::test]
    async fn asks_an_app_server_and_lets_it_exit() {
        let server = app_server(Duration::from_secs(20));
        assert_eq!(
            server.predict(request()).await,
            Ok(Some("Commit and install it".into()))
        );
        // A paginated thread is forked by id alone (the fixture refuses a
        // path then).
        let mut paginated = request();
        paginated.rollout = None;
        paginated.turn = "paginated".into();
        assert_eq!(
            server.predict(paginated).await,
            Ok(Some("Commit and install it".into()))
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn claude_predicts_in_a_fork_it_never_persists() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let fixture = dir.path().join("claude");
        std::fs::write(&fixture, r#"#!/usr/bin/env python3
import sys,json
a=sys.argv
parent=a[a.index("--resume")+1]
assert "--fork-session" in a and "--no-session-persistence" in a and "--safe-mode" in a
assert a[a.index("--tools")+1]=="" and "--strict-mcp-config" in a
assert "predict" in a[a.index("--append-system-prompt")+1]
q=sys.stdin.read()
assert "suggestion" in q
answer={"null":json.dumps({"suggestion":None}),"pros":"Sure, here you go"}.get(parent[:4],json.dumps({"suggestion":"Run the"+chr(10)+"tests"}))
print(json.dumps({"type":"result","subtype":"success","is_error":False,"result":answer,"session_id":"22222222-2222-4222-8222-222222222222"}))
"#).unwrap();
        std::fs::set_permissions(&fixture, std::fs::Permissions::from_mode(0o700)).unwrap();
        let fork = ClaudeFork::with_program(fixture, Duration::from_secs(20));
        let ask = |thread: &str| Request {
            provider: "claude".into(),
            thread: thread.into(),
            turn: "a2".into(),
            rollout: None,
            cwd: dir.path().into(),
            transcript_bytes: 1024,
        };
        assert_eq!(
            fork.predict(ask("11111111-1111-4111-8111-111111111111"))
                .await,
            Ok(Some("Run the tests".into()))
        );
        assert_eq!(
            fork.predict(ask("null-1111-4111-8111-111111111111")).await,
            Ok(None)
        );
        assert_eq!(
            fork.predict(ask("pros-1111-4111-8111-111111111111")).await,
            Err("answer")
        );
    }

    /// A Claude prediction starts no fork for a session whose folder is gone
    /// or whose transcript is too long to load in time, and its timeout is
    /// told by kind, not by English words.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_claude_prediction_skips_what_it_cannot_fork_in_time() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let fixture = dir.path().join("claude");
        std::fs::write(
            &fixture,
            "#!/usr/bin/env python3\nimport os,sys,time\n\
             open(os.path.join(os.path.dirname(sys.argv[0]),'ran'),'a').write('ran')\n\
             time.sleep(30)\n",
        )
        .unwrap();
        std::fs::set_permissions(&fixture, std::fs::Permissions::from_mode(0o700)).unwrap();
        let ran = dir.path().join("ran");
        let fork = ClaudeFork::with_program(fixture, Duration::from_secs(1));
        let ask = |cwd: PathBuf, transcript_bytes: u64| Request {
            provider: "claude".into(),
            thread: "11111111-1111-4111-8111-111111111111".into(),
            turn: "a2".into(),
            rollout: None,
            cwd,
            transcript_bytes,
        };
        let here = dir.path().to_path_buf();
        assert_eq!(
            fork.predict(ask(dir.path().join("deleted-project"), 1024))
                .await,
            Err("cwd-missing")
        );
        assert_eq!(
            fork.predict(ask(here.clone(), MAX_CLAUDE_TRANSCRIPT + 1))
                .await,
            Err("too-large")
        );
        assert!(!ran.exists(), "neither starts a fork");
        // At the limit it forks; the fixture never answers. `timeout` says
        // the fork started: a fork that failed to start is `spawn`.
        assert_eq!(
            fork.predict(ask(here, MAX_CLAUDE_TRANSCRIPT)).await,
            Err("timeout")
        );
    }

    #[tokio::test]
    async fn a_failed_turn_or_a_silent_server_gives_nothing() {
        let failing = app_server(Duration::from_secs(20));
        let mut failed = request();
        failed.turn = "fail".into();
        assert_eq!(failing.predict(failed).await, Err("turn"));
        let mut silent = request();
        silent.turn = "hang".into();
        let started = std::time::Instant::now();
        let slow = app_server(Duration::from_secs(1));
        assert_eq!(slow.predict(silent).await, Err("timeout"));
        assert!(started.elapsed() < Duration::from_secs(10));
    }
}
