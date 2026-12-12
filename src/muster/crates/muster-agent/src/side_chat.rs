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
use std::{path::Path, process::Stdio, time::Duration};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub const MAX_EXCHANGES: usize = 8;
pub const MAX_QUESTION: usize = 8 * 1024;
const MAX_ANSWER: usize = 24 * 1024;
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

pub(crate) async fn ask(source: &Discovered, r: &Question) -> Result<String, Error> {
    let ask = source.provider.driver().side_chat().filter(|_| {
        source.id == r.session
            && crate::viewer::is_uuid(&source.id)
            && !source.hidden
            && !source.archived
    });
    let Some(ask) = ask else {
        return Err(Error::Unavailable(crate::display!(
            agent_errors::SIDE_CHAT_REQUIRES_LOCAL_CODEX_CLAUDE
        )));
    };
    let input = prompt(r)?;
    let _slot = WORKERS.try_acquire().map_err(|_| {
        Error::Conflict(crate::display!(
            agent_errors::TWO_SIDE_QUESTIONS_ALREADY_RUNNING
        ))
    })?;
    let program =
        crate::cli::runtime::program::resolve(source.provider.as_str()).ok_or_else(|| {
            Error::Unavailable(crate::display!(
                agent_errors::INSTALL_NATIVE_CLI_FOR_SIDE_CHAT,
                provider = source.provider.as_str()
            ))
        })?;
    let answer = ask(&program, source, &input).await?;
    if answer.trim().is_empty() || answer.len() > MAX_ANSWER {
        return Err(Error::Unavailable(crate::display!(
            agent_errors::SIDE_ANSWER_EMPTY_TOO_LONG_TRY
        )));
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
        .map_err(|_| {
            Error::Unavailable(crate::display!(
                agent_errors::CODEX_COULD_NOT_ANSWER_TEMPORARY_FORK
            ))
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
            Duration::from_secs(60),
        )
        .await
        .map_err(|error| match error {
            Error::Unavailable(message) if message.contains("timed out") => Error::Unavailable(
                crate::display!(agent_errors::CLAUDE_SIDE_QUESTION_TIMED_OUT),
            ),
            error => error,
        })
    })
}

/// One answer from a fork of a Claude Code session that is never persisted,
/// runs no tools, MCP servers or slash commands, and answers `input` as its
/// prompt; side chat and composer predictions (ADR 0413) share it.
pub(crate) async fn claude_fork(
    program: &Path,
    parent: &str,
    cwd: &Path,
    input: &str,
    instructions: &str,
    deadline: Duration,
) -> Result<String, Error> {
    let failed = || {
        Error::Unavailable(crate::display!(
            agent_errors::CLAUDE_COULD_NOT_ANSWER_TEMPORARY_FORK
        ))
    };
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
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| failed())?;
    let mut stdin = child.stdin.take().ok_or_else(failed)?;
    let stdout = child.stdout.take().ok_or_else(failed)?;
    tokio::time::timeout(deadline, async {
        stdin
            .write_all(input.as_bytes())
            .await
            .map_err(|_| failed())?;
        drop(stdin);
        let mut bytes = Vec::new();
        const LIMIT: u64 = 256 * 1024;
        stdout
            .take(LIMIT)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| failed())?;
        if bytes.len() as u64 == LIMIT || !child.wait().await.map_err(|_| failed())?.success() {
            return Err(failed());
        }
        let v: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| failed())?;
        if v["type"] != "result"
            || v["subtype"] != "success"
            || v["is_error"] != false
            || !v["session_id"]
                .as_str()
                .is_some_and(|id| crate::viewer::is_uuid(id) && !id.eq_ignore_ascii_case(parent))
        {
            return Err(failed());
        }
        v["result"].as_str().map(str::to_owned).ok_or_else(failed)
    })
    .await
    .map_err(|_| Error::Unavailable(crate::display!(agent_errors::CLAUDE_FORK_TIMED_OUT)))?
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
                // A side question forks the conversation with this host's
                // own Claude Code login; one in Orca's own folder runs on
                // Orca's model route instead (ADR 0462).
                if self.config.in_orca_claude_home(&source.path) {
                    return Err(Error::Unavailable(crate::display!(
                        agent_errors::SIDE_CHAT_ORCA_CLAUDE_CONFIG_FOLDER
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
            self.runtime.spawn(async move {
                let answer = ask(&source, &question).await;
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
        assert!(ask("bad").await.is_err());
    }
}
