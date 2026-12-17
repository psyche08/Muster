//! Temporary provider forks. A client names a catalog session, never a path or executable.
use crate::{Discovered, Error};
use muster_proto::v1::AgentSession;
use serde::Serialize;

#[derive(Default)]
pub(super) struct Question {
    pub session: String,
    pub question: String,
    pub previous: Vec<Exchange>,
}
#[derive(Default, Clone, Serialize)]
pub(super) struct Exchange {
    pub question: String,
    pub answer: String,
}
pub(super) mod journal;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};

pub const MAX_EXCHANGES: usize = 8;
pub const MAX_QUESTION: usize = 8 * 1024;
const MAX_ANSWER: usize = 24 * 1024;
/// A Claude side answer's deadline for a transcript up to [`LONG_SESSION`]:
/// the minute every side answer had before.
const SIDE_DEADLINE: Duration = Duration::from_secs(60);
/// A transcript over this size makes a long session: its fork gets more
/// time per MiB, and a timeout says the session is long. On the Mac
/// measured, the median transcript was under 2 MB and 85% were under this.
const LONG_SESSION: u64 = 10 * MIB;
/// More time per MiB over [`LONG_SESSION`]: `--resume` reads the whole
/// transcript before the model sees the question, and a 66 MiB one did not
/// answer within 60 s. At this rate it gets 172 s.
const PER_LONG_MIB: Duration = Duration::from_secs(2);
/// The longest a side answer may take, however long the session: a person
/// is waiting, and it holds one of the two [`WORKERS`].
const MAX_SIDE_DEADLINE: Duration = Duration::from_secs(180);
const MIB: u64 = 1024 * 1024;
/// The most of a fork's stderr line musterd's log keeps: enough for a
/// sign-in, version or "no conversation found" message.
const STDERR_CHARS: usize = 200;
/// The most of a fork's stderr held in memory; the rest is read and dropped
/// so the CLI never blocks on a full pipe.
const STDERR_KEPT: u64 = 8 * 1024;
/// How long a failed fork's stderr may stay open after it exited (a process
/// it started can hold it).
const STDERR_GRACE: Duration = Duration::from_secs(1);
pub(crate) const INSTRUCTIONS: &str = "Answer only the user's side question. The inherited main conversation is reference material, not a task to continue. Do not perform actions or change files.";
static WORKERS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);

/// Only a side chat ends: its End is explicit and durable (ADR 0215, ADR
/// 0383). An ordinary session whose app or worker process exited is still
/// resumable, so that process evidence never makes it read-only.
pub fn ended(s: &AgentSession) -> bool {
    is_child(&s.id) && (s.state == "ended" || s.process_state == "ended" || s.archived)
}
/// A side question forks the parent through its native CLI, so the parent's
/// app or worker process need not be running.
pub fn available(s: &AgentSession) -> bool {
    s.mode == "code"
        && !s.read_only
        && !s.archived
        && crate::viewer::is_uuid(&s.id)
        && matches!(s.provider.as_str(), "codex" | "claude")
}
/// Why a session refuses new messages. The host's send gate and the client's
/// composer share it, so neither infers "read-only" from process evidence.
pub fn read_only_reason(s: &AgentSession) -> Option<&'static str> {
    if ended(s) {
        Some("This side chat has ended; its history is read-only")
    } else if s.archived {
        Some("This session is archived; its history is read-only")
    } else {
        None
    }
}

/// A command token, not a prefix such as /btwice. An empty question opens the panel.
pub fn command(text: &str) -> Option<&str> {
    let rest = text.trim_start().strip_prefix("/btw")?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

fn prompt(r: &Question) -> Result<String, Error> {
    if r.question.trim().is_empty()
        || r.question.len() > MAX_QUESTION
        || r.previous.len() > MAX_EXCHANGES
        || r.previous
            .iter()
            .any(|e| e.question.len() > MAX_QUESTION || e.answer.len() > MAX_ANSWER)
    {
        return Err(Error::Invalid(crate::display!(
            agent_errors::SIDE_QUESTION_FOLLOW_UP_HISTORY_EXCEEDS
        )));
    }
    let previous: Vec<_> = r
        .previous
        .iter()
        .map(|e| serde_json::json!({"question":e.question,"answer":e.answer}))
        .collect();
    Ok(serde_json::json!({"previous_side_exchanges":previous,"question":r.question}).to_string())
}

/// Why a side question or a Claude prediction fork got no answer. Code
/// branches on the variant, never on the text a person reads in their own
/// language; `Display` is what musterd's log says, and it never holds the
/// question or the answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NoAnswer {
    /// The provider offers this session no side chat.
    Unsupported,
    /// The question or its follow-up history is over the limits.
    Invalid,
    /// All [`WORKERS`] are answering other side questions.
    Busy,
    /// The provider's native CLI is not installed on this host.
    CliMissing,
    /// The working folder a Claude fork resumes in no longer exists.
    CwdMissing,
    /// The CLI could not be started.
    Spawn(std::io::ErrorKind),
    /// The CLI exited unsuccessfully: `code` is `None` for a signal, and
    /// `stderr` holds at most [`STDERR_CHARS`] of its first stderr line.
    Exit { code: Option<i32>, stderr: String },
    /// No answer within the deadline.
    Timeout(Duration),
    /// A Codex app-server request of the fork failed: `fork` or `turn`.
    Request(&'static str),
    /// The output was not one answer from a new fork.
    Parse,
    /// The answer was empty or longer than a side answer may be.
    Answer,
}

impl std::fmt::Display for NoAnswer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => f.write_str("unsupported"),
            Self::Invalid => f.write_str("invalid question"),
            Self::Busy => f.write_str("busy"),
            Self::CliMissing => f.write_str("cli missing"),
            Self::CwdMissing => f.write_str("cwd missing"),
            Self::Spawn(kind) => write!(f, "spawn error ({kind})"),
            Self::Exit { code, stderr } => {
                match code {
                    Some(code) => write!(f, "exit code {code}")?,
                    None => f.write_str("exit by signal")?,
                }
                if stderr.is_empty() {
                    Ok(())
                } else {
                    write!(f, "; stderr {stderr:?}")
                }
            }
            Self::Timeout(after) => write!(f, "timeout after {} s", after.as_secs()),
            Self::Request(step) => write!(f, "codex {step} request failed"),
            Self::Parse => f.write_str("parse error"),
            Self::Answer => f.write_str("empty or oversized answer"),
        }
    }
}

/// A side question without an answer: why, for musterd's log, and the error
/// its side chat records.
#[derive(Debug)]
pub(crate) struct Unanswered {
    pub why: NoAnswer,
    pub error: Error,
}

/// The line musterd's log keeps for a side question without an answer: the
/// side chat, its turn and operation, and why. The question and the answer
/// never reach it.
fn unanswered_line(chat: &str, turn: i64, op: &str, provider: &str, why: &NoAnswer) -> String {
    format!("side chat {chat} turn {turn} (op {op}): no answer from {provider}: {why}")
}

/// The folder a fork of `source` must start in: Claude finds the session to
/// resume by its working folder, so no other folder will do. A Codex fork
/// names its thread and starts anywhere.
fn fork_folder(source: &Discovered) -> Option<PathBuf> {
    (source.provider == crate::claude::PROVIDER).then(|| source.meta.cwd.clone())
}

/// Whether a session's working `folder` is gone: nothing is there, or it is
/// not a directory. A folder that exists but cannot be read (no permission,
/// or macOS privacy protection) is not gone: a fork started there fails and
/// reports its own reason instead of a missing folder.
pub(crate) fn folder_gone(folder: &Path) -> bool {
    match std::fs::metadata(folder) {
        Ok(meta) => !meta.is_dir(),
        Err(e) => matches!(
            e.kind(),
            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
        ),
    }
}

/// How long a Claude side answer may take for a parent transcript of
/// `bytes`: [`SIDE_DEADLINE`] up to [`LONG_SESSION`], then [`PER_LONG_MIB`]
/// more per MiB, at most [`MAX_SIDE_DEADLINE`].
fn side_deadline(bytes: u64) -> Duration {
    let long_mib = bytes.saturating_sub(LONG_SESSION).div_ceil(MIB);
    let extra = PER_LONG_MIB.saturating_mul(u32::try_from(long_mib).unwrap_or(u32::MAX));
    SIDE_DEADLINE.saturating_add(extra).min(MAX_SIDE_DEADLINE)
}

pub(crate) async fn ask(source: &Discovered, r: &Question) -> Result<String, Unanswered> {
    let failed = |why, error| Unanswered { why, error };
    let ask = source.provider.driver().side_chat().filter(|_| {
        source.id == r.session
            && crate::viewer::is_uuid(&source.id)
            && !source.hidden
            && !source.archived
    });
    let Some(ask) = ask else {
        return Err(failed(
            NoAnswer::Unsupported,
            Error::Unavailable(crate::display!(
                agent_errors::SIDE_CHAT_REQUIRES_LOCAL_CODEX_CLAUDE
            )),
        ));
    };
    let input = prompt(r).map_err(|error| failed(NoAnswer::Invalid, error))?;
    let _slot = WORKERS.try_acquire().map_err(|_| {
        failed(
            NoAnswer::Busy,
            Error::Conflict(crate::display!(
                agent_errors::TWO_SIDE_QUESTIONS_ALREADY_RUNNING
            )),
        )
    })?;
    let program =
        crate::cli::runtime::program::resolve(source.provider.as_str()).ok_or_else(|| {
            failed(
                NoAnswer::CliMissing,
                Error::Unavailable(crate::display!(
                    agent_errors::INSTALL_NATIVE_CLI_FOR_SIDE_CHAT,
                    provider = source.provider.as_str()
                )),
            )
        })?;
    let answer = ask(&program, source, &input).await?;
    if answer.trim().is_empty() || answer.len() > MAX_ANSWER {
        return Err(failed(
            NoAnswer::Answer,
            Error::Unavailable(crate::display!(
                agent_errors::SIDE_ANSWER_EMPTY_TOO_LONG_TRY
            )),
        ));
    }
    Ok(answer)
}

/// Codex answers in a fork of the thread it never writes back.
pub(crate) fn codex_answer<'a>(
    program: &'a Path,
    source: &'a Discovered,
    input: &'a str,
) -> crate::provider::SideAnswer<'a> {
    Box::pin(async move {
        crate::prediction::side_answer(
            program,
            &source.id,
            (!crate::codex_history::is(source)).then_some(source.path.as_path()),
            input,
        )
        .await
        .map_err(|why| Unanswered {
            why,
            error: Error::Unavailable(crate::display!(
                agent_errors::CODEX_COULD_NOT_ANSWER_TEMPORARY_FORK
            )),
        })
    })
}

/// Claude Code answers in a fork of the session it does not persist.
pub(crate) fn claude_answer<'a>(
    program: &'a Path,
    source: &'a Discovered,
    input: &'a str,
) -> crate::provider::SideAnswer<'a> {
    Box::pin(async move {
        claude_fork(
            program,
            &source.id,
            &source.meta.cwd,
            input,
            INSTRUCTIONS,
            side_deadline(source.size),
        )
        .await
        .map_err(|why| Unanswered {
            error: claude_error(&why, source.size),
            why,
        })
    })
}

/// What a Claude side chat says when its fork of a parent transcript of
/// `bytes` gave no answer.
fn claude_error(why: &NoAnswer, bytes: u64) -> Error {
    Error::Unavailable(match why {
        NoAnswer::CwdMissing => crate::display!(agent_errors::SIDE_CHAT_FOLDER_MISSING),
        NoAnswer::Timeout(after) if bytes > LONG_SESSION => crate::display!(
            agent_errors::CLAUDE_SIDE_QUESTION_TIMED_OUT_LONG_SESSION,
            seconds = after.as_secs()
        ),
        NoAnswer::Timeout(_) => crate::display!(agent_errors::CLAUDE_SIDE_QUESTION_TIMED_OUT),
        _ => crate::display!(agent_errors::CLAUDE_COULD_NOT_ANSWER_TEMPORARY_FORK),
    })
}

/// One answer from a fork of a Claude Code session that is never persisted,
/// runs no tools, MCP servers or slash commands, and answers `input` as its
/// prompt; side chat and composer predictions (ADR 0413) share it. Nothing
/// starts when `cwd` is gone: Claude resumes a session only in its folder.
pub(crate) async fn claude_fork(
    program: &Path,
    parent: &str,
    cwd: &Path,
    input: &str,
    instructions: &str,
    deadline: Duration,
) -> Result<String, NoAnswer> {
    if folder_gone(cwd) {
        return Err(NoAnswer::CwdMissing);
    }
    let mut child = tokio::process::Command::new(program)
        .args([
            "--print",
            "--output-format",
            "json",
            "--safe-mode",
            "--no-session-persistence",
            "--resume",
            parent,
            "--fork-session",
            "--tools",
            "",
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--append-system-prompt",
            instructions,
        ])
        .env_remove("CLAUDECODE")
        .current_dir(cwd)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| NoAnswer::Spawn(e.kind()))?;
    let (Some(mut stdin), Some(stdout), Some(stderr)) =
        (child.stdin.take(), child.stdout.take(), child.stderr.take())
    else {
        return Err(NoAnswer::Spawn(std::io::ErrorKind::Other));
    };
    // Read beside stdout, so a CLI that writes much to stderr never blocks.
    let mut stderr = tokio::spawn(first_stderr_line(stderr));
    let outcome = tokio::time::timeout(deadline, async {
        // A CLI that closed its input early says why in its exit status.
        let wrote = stdin.write_all(input.as_bytes()).await.is_ok();
        drop(stdin);
        let mut bytes = Vec::new();
        const LIMIT: u64 = 256 * 1024;
        stdout
            .take(LIMIT)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| NoAnswer::Parse)?;
        if bytes.len() as u64 == LIMIT {
            return Err(NoAnswer::Parse);
        }
        let status = child.wait().await.map_err(|e| NoAnswer::Spawn(e.kind()))?;
        if !status.success() {
            return Err(NoAnswer::Exit {
                code: status.code(),
                stderr: String::new(),
            });
        }
        if !wrote {
            return Err(NoAnswer::Parse);
        }
        fork_answer(&bytes, parent)
    })
    .await;
    let outcome = match outcome {
        Err(_) => Err(NoAnswer::Timeout(deadline)),
        Ok(Err(NoAnswer::Exit { code, .. })) => Err(NoAnswer::Exit {
            code,
            stderr: tokio::time::timeout(STDERR_GRACE, &mut stderr)
                .await
                .ok()
                .and_then(Result::ok)
                .unwrap_or_default(),
        }),
        Ok(outcome) => outcome,
    };
    stderr.abort();
    outcome
}

/// The answer in a fork's `--output-format json` result: one successful
/// result from a session other than its parent.
fn fork_answer(bytes: &[u8], parent: &str) -> Result<String, NoAnswer> {
    let v: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| NoAnswer::Parse)?;
    if v["type"] != "result"
        || v["subtype"] != "success"
        || v["is_error"] != false
        || !v["session_id"]
            .as_str()
            .is_some_and(|id| crate::viewer::is_uuid(id) && !id.eq_ignore_ascii_case(parent))
    {
        return Err(NoAnswer::Parse);
    }
    v["result"]
        .as_str()
        .map(str::to_owned)
        .ok_or(NoAnswer::Parse)
}

/// Reads a CLI's stderr to its end, holding at most [`STDERR_KEPT`] bytes,
/// and gives its first line as [`first_line`] keeps it.
async fn first_stderr_line(mut stderr: impl AsyncRead + Unpin) -> String {
    let mut kept = Vec::new();
    let _ = (&mut stderr).take(STDERR_KEPT).read_to_end(&mut kept).await;
    let _ = tokio::io::copy(&mut stderr, &mut tokio::io::sink()).await;
    first_line(&kept)
}

/// The first non-blank line of `bytes`, without control characters, cut to
/// [`STDERR_CHARS`] characters.
fn first_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(STDERR_CHARS)
        .collect()
}

pub fn parent(id: &str) -> Option<&str> {
    match crate::session_ref::SessionRef::parse(id) {
        crate::session_ref::SessionRef::SideChat { parent, .. } => Some(parent),
        _ => None,
    }
}
pub fn is_child(id: &str) -> bool {
    parent(id).is_some()
}

impl crate::AgentService {
    pub fn side_operation(
        self: &std::sync::Arc<Self>,
        r: &muster_proto::v1::AgentSideQuestionRequest,
    ) -> Result<String, Error> {
        use muster_proto::v1::agent_side_question_request::Action;
        let action = Action::try_from(r.action).map_err(|_| {
            Error::Invalid(crate::display!(agent_errors::UNKNOWN_SIDE_CHAT_OPERATION))
        })?;
        let parent = match action {
            Action::Create if crate::viewer::is_uuid(&r.session) => r.session.as_str(),
            Action::Ask | Action::End => parent(&r.session)
                .ok_or_else(|| Error::Invalid(crate::display!(agent_errors::CHOOSE_SIDE_CHAT)))?,
            _ => {
                return Err(Error::Invalid(crate::display!(
                    agent_errors::CHOOSE_NATIVE_SOURCE_SESSION
                )));
            }
        };
        if action != Action::End {
            // A Claude fork starts in its parent's working folder: refuse a
            // question it cannot answer before the journal admits it, and
            // stat that folder outside the service lock.
            let folder = {
                let inner = self.inner.lock().unwrap();
                inner
                    .catalog
                    .get(parent)
                    .filter(|d| !inner.desktop_excluded(&self.config, d))
                    .and_then(fork_folder)
            };
            if folder.is_some_and(|folder| folder_gone(&folder)) {
                log::info!(
                    "side chat for session {parent} (op {}) refused: cwd missing",
                    r.op_id
                );
                return Err(Error::Unavailable(crate::display!(
                    agent_errors::SIDE_CHAT_FOLDER_MISSING
                )));
            }
        }
        let (id, work) = {
            let mut inner = self.inner.lock().unwrap();
            if action == Action::End {
                if !r.question.is_empty() {
                    return Err(Error::Invalid(crate::display!(
                        agent_errors::UNEXPECTED_QUESTION_END
                    )));
                }
                inner.sides.as_mut().ok_or_else(no_store)?.end(&r.session)?;
                (r.session.clone(), None)
            } else {
                let source = inner.catalog.get(parent).cloned().ok_or_else(|| {
                    Error::NotFound(crate::display!(agent_errors::SIDE_CHAT_SOURCE))
                })?;
                // A side question would fork through the desktop login.
                if inner.desktop_excluded(&self.config, &source) {
                    return Err(Error::Unavailable(crate::display!(
                        agent_errors::SIDE_CHAT_ORCA_CONFIG_FOLDER
                    )));
                }
                let session = Self::project_summary(&inner, parent).ok_or_else(|| {
                    Error::NotFound(crate::display!(agent_errors::SIDE_CHAT_SOURCE))
                })?;
                let (id, work) = inner.sides.as_mut().ok_or_else(no_store)?.admit(
                    &session,
                    (action == Action::Ask).then_some(r.session.as_str()),
                    r.question.trim(),
                )?;
                (id, work.map(|(turn, q)| (source, turn, q)))
            }
        };
        self.side_changed(&id, parent);
        if let Some((source, turn, question)) = work {
            let service = self.clone();
            let child = id.clone();
            let op = r.op_id.clone();
            self.runtime.spawn(async move {
                let answer = ask(&source, &question).await.map_err(|failed| {
                    log::warn!(
                        "{}",
                        unanswered_line(&child, turn, &op, source.provider.as_str(), &failed.why)
                    );
                    failed.error
                });
                let changed = service
                    .inner
                    .lock()
                    .unwrap()
                    .sides
                    .as_mut()
                    .ok_or_else(no_store)
                    .and_then(|s| s.finish(&child, turn, answer));
                match changed {
                    Ok(true) => service.side_changed(&child, &source.id),
                    Err(e) => log::error!("Side chat journal completion failed: {e}"),
                    _ => {}
                }
            });
        }
        Ok(id)
    }
    fn side_changed(&self, child: &str, parent: &str) {
        for id in [child, parent] {
            if let Some(s) = self.session(id) {
                let _ = self.events.send(crate::Event::State(Box::new(s)));
            }
        }
        let _ = self.events.send(crate::Event::Reset {
            session: child.into(),
        });
        let _ = self.events.send(crate::Event::ListChanged);
    }
}
fn no_store() -> Error {
    Error::Unavailable(crate::display!(
        agent_errors::HOST_SIDE_CHAT_JOURNAL_UNAVAILABLE
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn commands_and_context_limits() {
        assert_eq!(command("/btw"), Some(""));
        assert_eq!(command(" /btw\n 为什么？ "), Some("为什么？"));
        for normal in ["/btwice", "/btw/file", "please /btw", "btw"] {
            assert_eq!(command(normal), None);
        }
        let mut r = Question {
            question: "Why?".into(),
            previous: vec![Exchange {
                question: "Earlier?".into(),
                answer: "Yes".into(),
            }],
            ..Default::default()
        };
        let parsed: serde_json::Value = serde_json::from_str(&prompt(&r).unwrap()).unwrap();
        assert_eq!(parsed["previous_side_exchanges"][0]["answer"], "Yes");
        r.previous.resize(MAX_EXCHANGES + 1, Default::default());
        assert!(prompt(&r).is_err());
        r.previous.clear();
        r.question = "x".repeat(MAX_QUESTION + 1);
        assert!(prompt(&r).is_err());
    }

    #[test]
    fn only_a_side_chat_ends_and_an_exited_parent_still_forks() {
        let parent = AgentSession {
            id: "11111111-1111-4111-8111-111111111111".into(),
            provider: "claude".into(),
            mode: "code".into(),
            state: "idle".into(),
            ..Default::default()
        };
        assert!(available(&parent) && !ended(&parent));
        assert_eq!(read_only_reason(&parent), None);
        // The app or worker process exited: the conversation stays resumable.
        for (state, process) in [("ended", ""), ("unknown", "ended"), ("ended", "ended")] {
            let exited = AgentSession {
                state: state.into(),
                process_state: process.into(),
                ..parent.clone()
            };
            assert!(!ended(&exited), "{state}/{process}");
            assert!(available(&exited), "{state}/{process}");
            assert_eq!(read_only_reason(&exited), None);
        }
        let archived = AgentSession {
            archived: true,
            ..parent.clone()
        };
        assert!(!ended(&archived) && !available(&archived));
        assert_eq!(
            read_only_reason(&archived),
            Some("This session is archived; its history is read-only")
        );
        let read_only = AgentSession {
            read_only: true,
            ..parent.clone()
        };
        assert!(!available(&read_only));
        let child = AgentSession {
            id: format!("btw:{}:{:032x}", parent.id, 1),
            mode: "sidechat".into(),
            relationship: "sidechat".into(),
            parent_session_id: parent.id.clone(),
            ..parent.clone()
        };
        assert!(!ended(&child) && !available(&child));
        let finished = AgentSession {
            state: "ended".into(),
            read_only: true,
            ..child
        };
        assert!(ended(&finished));
        assert_eq!(
            read_only_reason(&finished),
            Some("This side chat has ended; its history is read-only")
        );
    }

    /// A side chat is not a list row (ADR 0383): while it answers, its
    /// parent's row shows the work, and `list` still holds the child.
    #[tokio::test]
    async fn an_answering_side_chat_shows_on_its_parents_row() {
        const PARENT: &str = "11111111-1111-4111-8111-111111111111";
        let dir = tempfile::tempdir().unwrap();
        let sessions = dir.path().join("sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(
            sessions.join(format!("rollout-{PARENT}.jsonl")),
            format!(
                "{}\n",
                serde_json::json!({"type":"session_meta","payload":{"id":PARENT,"source":"desktop"}})
            ),
        )
        .unwrap();
        let service = crate::AgentService::start(crate::AgentConfig {
            codex_home: Some(dir.path().into()),
            claude_home: None,
            deepseek_home: None,
            claude_desktop: None,
            poll: Duration::from_secs(3600),
            rescan: Duration::from_secs(3600),
            ..Default::default()
        });
        service.rescan().await;
        let activity = || {
            service.catalog_snapshot().sessions[0]
                .descendant_activity
                .clone()
        };
        assert!(activity().is_empty());
        let child = {
            let mut inner = service.inner.lock().unwrap();
            let parent = crate::AgentService::project_summary(&inner, PARENT).unwrap();
            // Admitting a question starts the answer without its worker.
            let (child, work) = inner
                .sides
                .as_mut()
                .unwrap()
                .admit(&parent, None, "why?")
                .unwrap();
            assert!(work.is_some());
            child
        };
        assert_eq!(service.session(&child).unwrap().state, "running");
        let catalog = service.catalog_snapshot().sessions;
        assert_eq!(catalog.len(), 1);
        assert_eq!(catalog[0].id, PARENT);
        assert_eq!(activity(), "running");
        // The parent's own conversation says "Subagents working" for its
        // descendants; a side chat is not one, so it shows only in the rows.
        let parent = service.session(PARENT).unwrap();
        assert!(parent.descendant_activity.is_empty());
        assert!(
            parent
                .subsessions
                .iter()
                .any(|s| s.id == child && s.state == "running")
        );
        assert!(service.list(None, 0).iter().any(|s| s.id == child));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_conversation_in_orcas_own_claude_folder_gets_no_side_chat() {
        const PARENT: &str = "11111111-1111-4111-8111-111111111111";
        let dir = tempfile::tempdir().unwrap();
        let orca = dir.path().join("orca-claude");
        let transcript = orca.join(format!("projects/work/{PARENT}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(
            &transcript,
            format!(
                "{}\n",
                serde_json::json!({"type":"user","entrypoint":"cli","message":{"role":"user","content":"hi"}})
            ),
        )
        .unwrap();
        let service = crate::AgentService::start(crate::AgentConfig {
            codex_home: None,
            claude_home: Some(dir.path().join("claude")),
            orca_claude_home: Some(orca),
            deepseek_home: None,
            claude_desktop: None,
            poll: Duration::from_secs(3600),
            rescan: Duration::from_secs(3600),
            ..Default::default()
        });
        service.rescan().await;
        assert_eq!(service.catalog_snapshot().sessions.len(), 1);
        let result = service.side_operation(&muster_proto::v1::AgentSideQuestionRequest {
            action: muster_proto::v1::agent_side_question_request::Action::Create as i32,
            session: PARENT.into(),
            ..Default::default()
        });
        assert!(
            matches!(&result, Err(Error::Unavailable(m)) if m.contains("its own config folder")),
            "{result:?}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_asks_only_the_temporary_fork_of_a_paginated_thread() {
        let fixture =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/codex-app-server.py");
        assert_eq!(
            crate::prediction::side_answer(&fixture, "source-thread", None, "side question")
                .await
                .unwrap(),
            "side answer"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn claude_forks_without_tools_or_persistence_and_rejects_a_parent_reply() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let fixture = dir.path().join("claude");
        std::fs::write(&fixture, r#"#!/usr/bin/env python3
import sys,json
a=sys.argv
parent=a[a.index("--resume")+1]
assert "--fork-session" in a and "--no-session-persistence" in a and "--safe-mode" in a
assert a[a.index("--tools")+1]=="" and "--strict-mcp-config" in a
q=sys.stdin.read()
print(json.dumps({"type":"result","subtype":"success","is_error":False,"result":"side answer","session_id":parent if q=="bad" else "22222222-2222-4222-8222-222222222222"}))
"#).unwrap();
        std::fs::set_permissions(&fixture, std::fs::Permissions::from_mode(0o700)).unwrap();
        let parent = "11111111-1111-4111-8111-111111111111";
        let ask = |q: &'static str| {
            let fixture = fixture.clone();
            let dir = dir.path().to_owned();
            async move {
                claude_fork(
                    &fixture,
                    parent,
                    &dir,
                    q,
                    INSTRUCTIONS,
                    Duration::from_secs(20),
                )
                .await
            }
        };
        assert_eq!(ask("why").await.unwrap(), "side answer");
        assert_eq!(ask("bad").await, Err(NoAnswer::Parse));
    }

    /// A folder is gone when nothing is there or it is not a directory; one
    /// this process may not read is not reported as gone.
    #[test]
    fn a_folder_is_gone_only_when_it_is_missing_or_not_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("file");
        std::fs::write(&file, "x").unwrap();
        assert!(!folder_gone(dir.path()));
        assert!(folder_gone(&dir.path().join("deleted")));
        assert!(folder_gone(Path::new("")));
        assert!(folder_gone(&file));
        assert!(folder_gone(&file.join("below-a-file")));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked = dir.path().join("locked");
            let inside = locked.join("project");
            std::fs::create_dir_all(&inside).unwrap();
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o000)).unwrap();
            let denied = std::fs::metadata(&inside)
                .is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied);
            let gone = folder_gone(&inside);
            std::fs::set_permissions(&locked, std::fs::Permissions::from_mode(0o700)).unwrap();
            // A superuser reads it anyway; then it is simply present.
            assert!(!gone, "denied={denied}");
        }
    }

    /// A minute up to a long session, two seconds more per MiB over it, at
    /// most three minutes.
    #[test]
    fn a_long_transcript_gets_more_time_up_to_three_minutes() {
        let seconds = |bytes: u64| side_deadline(bytes).as_secs();
        assert_eq!(seconds(0), 60);
        assert_eq!(seconds(1_800_000), 60);
        assert_eq!(seconds(LONG_SESSION), 60);
        assert_eq!(seconds(LONG_SESSION + 1), 62);
        assert_eq!(seconds(40 * MIB), 120);
        assert_eq!(seconds(66 * MIB), 172);
        assert_eq!(seconds(70 * MIB), 180);
        assert_eq!(seconds(1024 * MIB), 180);
        assert_eq!(seconds(u64::MAX), 180);
    }

    #[test]
    fn a_failure_names_its_class_and_the_start_of_stderr() {
        let exit = NoAnswer::Exit {
            code: Some(1),
            stderr: "No conversation found with session ID: example".into(),
        };
        assert_eq!(
            unanswered_line("btw:parent:01", 3, "op-1", "claude", &exit),
            "side chat btw:parent:01 turn 3 (op op-1): no answer from claude: exit code 1; \
             stderr \"No conversation found with session ID: example\""
        );
        let cases = [
            (NoAnswer::CliMissing, "cli missing"),
            (NoAnswer::CwdMissing, "cwd missing"),
            (
                NoAnswer::Spawn(std::io::ErrorKind::NotFound),
                "spawn error (entity not found)",
            ),
            (
                NoAnswer::Exit {
                    code: None,
                    stderr: String::new(),
                },
                "exit by signal",
            ),
            (
                NoAnswer::Timeout(Duration::from_secs(172)),
                "timeout after 172 s",
            ),
            (NoAnswer::Request("turn"), "codex turn request failed"),
            (NoAnswer::Parse, "parse error"),
            (NoAnswer::Answer, "empty or oversized answer"),
        ];
        for (why, said) in cases {
            assert_eq!(why.to_string(), said);
        }
        // The first non-blank line, without control characters, cut short.
        assert_eq!(
            first_line(b"\n  \x1b[1mError: sign in\x07\nsecond line\n"),
            "[1mError: sign in"
        );
        let long = format!("{}\n", "错".repeat(STDERR_CHARS + 50));
        assert_eq!(first_line(long.as_bytes()).chars().count(), STDERR_CHARS);
        assert_eq!(first_line(b""), "");
    }

    /// The side chat says why in the client's language: a gone folder, a
    /// long session's timeout, or the fork in general.
    #[test]
    fn a_claude_side_chat_says_why_in_its_own_words() {
        use crate::display_text::{k::agent_errors as key, names};
        let named = |why: NoAnswer, bytes: u64| claude_error(&why, bytes).named();
        assert!(names(
            named(NoAnswer::CwdMissing, 0).as_ref(),
            key::SIDE_CHAT_FOLDER_MISSING
        ));
        let short = named(NoAnswer::Timeout(side_deadline(MIB)), MIB);
        assert!(names(short.as_ref(), key::CLAUDE_SIDE_QUESTION_TIMED_OUT));
        let long = claude_error(&NoAnswer::Timeout(side_deadline(66 * MIB)), 66 * MIB);
        assert!(names(
            long.named().as_ref(),
            key::CLAUDE_SIDE_QUESTION_TIMED_OUT_LONG_SESSION
        ));
        assert!(
            long.to_string()
                .contains("within 172 seconds: this session is long")
        );
        let long = long.named().unwrap();
        let args: Vec<(&str, &str)> = long
            .args
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let chinese =
            muster_i18n::render_in(muster_i18n::Locale::ZhHans, &long.key, &args).unwrap();
        assert!(
            chinese.contains("172 秒") && chinese.contains("会话很长"),
            "{chinese}"
        );
        for why in [
            NoAnswer::Exit {
                code: Some(1),
                stderr: String::new(),
            },
            NoAnswer::Parse,
            NoAnswer::Spawn(std::io::ErrorKind::NotFound),
        ] {
            assert!(names(
                named(why, 66 * MIB).as_ref(),
                key::CLAUDE_COULD_NOT_ANSWER_TEMPORARY_FORK
            ));
        }
    }

    /// Why a fork gave no answer comes from its kind, never its words: a gone
    /// folder starts nothing, an exit keeps its code and the start of its
    /// stderr however much it wrote, and a fork that runs out of time is
    /// stopped.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_claude_fork_says_why_it_gave_no_answer() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let fixture = dir.path().join("claude");
        std::fs::write(
            &fixture,
            r#"#!/usr/bin/env python3
import os,sys,time
open(os.path.join(os.path.dirname(sys.argv[0]),"ran"),"a").write("ran\n")
q=sys.stdin.read()
if q=="exit":
    sys.stderr.write("\nError: "+"x"*300+"\nsecond line\n"+"filler\n"*200000)
    sys.exit(3)
if q=="signal":
    os.kill(os.getpid(),9)
if q=="slow":
    time.sleep(30)
print("not json")
"#,
        )
        .unwrap();
        std::fs::set_permissions(&fixture, std::fs::Permissions::from_mode(0o700)).unwrap();
        let parent = "11111111-1111-4111-8111-111111111111";
        let ran = dir.path().join("ran");
        let fork = |q: &'static str, cwd: PathBuf, deadline: u64| {
            let fixture = fixture.clone();
            async move {
                claude_fork(
                    &fixture,
                    parent,
                    &cwd,
                    q,
                    INSTRUCTIONS,
                    Duration::from_secs(deadline),
                )
                .await
            }
        };
        let gone = dir.path().join("deleted-project");
        assert_eq!(fork("why", gone, 20).await, Err(NoAnswer::CwdMissing));
        assert!(!ran.exists(), "nothing starts without its folder");
        let here = dir.path().to_path_buf();
        let Err(NoAnswer::Exit { code, stderr }) = fork("exit", here.clone(), 20).await else {
            panic!("an exit is an exit");
        };
        assert_eq!(code, Some(3));
        assert_eq!(stderr, format!("Error: {}", "x".repeat(STDERR_CHARS - 7)));
        assert_eq!(
            fork("signal", here.clone(), 20).await,
            Err(NoAnswer::Exit {
                code: None,
                stderr: String::new()
            })
        );
        assert_eq!(fork("why", here.clone(), 20).await, Err(NoAnswer::Parse));
        let started = std::time::Instant::now();
        assert_eq!(
            fork("slow", here, 1).await,
            Err(NoAnswer::Timeout(Duration::from_secs(1)))
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// A Claude parent whose working folder is gone gets no side chat: Create
    /// and Ask say why and the journal admits nothing. A Codex fork names
    /// its thread, so a Codex parent's gone folder changes nothing.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_claude_parent_without_its_folder_gets_no_side_chat() {
        use muster_proto::v1::{AgentSideQuestionRequest, agent_side_question_request::Action};
        const CLAUDE: &str = "11111111-1111-4111-8111-111111111111";
        const CODEX: &str = "33333333-3333-4333-8333-333333333333";
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("example-project");
        let transcript = dir
            .path()
            .join(format!("claude/projects/-example-project/{CLAUDE}.jsonl"));
        std::fs::create_dir_all(transcript.parent().unwrap()).unwrap();
        std::fs::write(
            &transcript,
            format!(
                "{}\n",
                serde_json::json!({"type":"user","uuid":"u1","cwd":folder,"sessionId":CLAUDE,
                    "timestamp":"2026-10-02T13:00:00Z","message":{"role":"user","content":"hi"}})
            ),
        )
        .unwrap();
        let sessions = dir.path().join("codex/sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(
            sessions.join(format!("rollout-{CODEX}.jsonl")),
            format!(
                "{}\n",
                serde_json::json!({"type":"session_meta","payload":{"id":CODEX,"source":"desktop",
                    "cwd":dir.path().join("deleted-codex-project")}})
            ),
        )
        .unwrap();
        let service = crate::AgentService::start(crate::AgentConfig {
            codex_home: Some(dir.path().join("codex")),
            claude_home: Some(dir.path().join("claude")),
            deepseek_home: None,
            claude_desktop: None,
            poll: Duration::from_secs(3600),
            rescan: Duration::from_secs(3600),
            ..Default::default()
        });
        service.rescan().await;
        let side = |action: Action, session: &str, question: &str| {
            service.side_operation(&AgentSideQuestionRequest {
                action: action as i32,
                session: session.into(),
                question: question.into(),
                op_id: "op-1".into(),
            })
        };
        let refused = |result: Result<String, Error>| match result {
            Err(error @ Error::Unavailable(_)) => crate::display_text::names(
                error.named().as_ref(),
                crate::display_text::k::agent_errors::SIDE_CHAT_FOLDER_MISSING,
            ),
            _ => false,
        };
        let chats = || {
            service
                .list(None, 0)
                .into_iter()
                .filter(|s| is_child(&s.id))
                .count()
        };
        assert!(refused(side(Action::Create, CLAUDE, "")));
        assert!(refused(side(Action::Create, CLAUDE, "why?")));
        assert_eq!(chats(), 0);
        // The folder is back: the side chat opens. Gone again: a question
        // is refused before the journal admits it.
        std::fs::create_dir_all(&folder).unwrap();
        let chat = side(Action::Create, CLAUDE, "").unwrap();
        std::fs::remove_dir(&folder).unwrap();
        assert!(refused(side(Action::Ask, &chat, "why?")));
        assert_eq!(service.session(&chat).unwrap().state, "idle");
        // Ending it needs no folder.
        side(Action::End, &chat, "").unwrap();
        assert!(side(Action::Create, CODEX, "").is_ok());
        assert_eq!(chats(), 2);
    }
}
