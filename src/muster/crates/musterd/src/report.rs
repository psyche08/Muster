//! Problem reports (ADR 0022). A member who may read agent sessions here
//! prepares a report: the tails of this device's logs and the chosen sessions
//! rendered as Markdown, all redacted on this device with the log upload's
//! redactor. It is kept here for review; only a submit from the same caller
//! signs it with the device key and sends it to the collector, which files it
//! as an issue in the owner's private repository.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use muster_logs::report::{self, Draft};
use muster_proto::v1;

use crate::{Daemon, Error};

/// Sessions in one report at most.
pub(crate) const MAX_SESSIONS: usize = 8;
/// Messages read from the end of each session.
pub(crate) const SESSION_TAIL: u32 = 500;
/// A prepared report waits this long for its submit.
const TTL: Duration = Duration::from_secs(15 * 60);
/// Prepared reports held at once; the oldest goes first.
const HELD: usize = 4;
/// Characters of a tool call or result kept in a session file.
const TOOL_TEXT: usize = 2000;
/// Characters of each file returned for review.
const EXCERPT: usize = 4000;

/// One session to include: its messages as the history page returns them.
pub(crate) struct Session {
    pub provider: String,
    pub id: String,
    pub messages: Vec<v1::AgentMessage>,
}

struct Held {
    caller: String,
    draft: Draft,
    at: Instant,
}

static HELD_REPORTS: LazyLock<Mutex<HashMap<String, Held>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Builds and holds a report for `caller` (who asked; the submit must come
/// from the same caller).
pub(crate) fn prepare(
    daemon: &Daemon,
    caller: String,
    sessions: Vec<Session>,
    description: &str,
    logs: bool,
) -> Result<v1::ReportPrepared, Error> {
    if daemon.config.report_url.is_none() {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::PROBLEM_REPORTS_OFF_DEVICE
        )));
    }
    if sessions.len() > MAX_SESSIONS {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::TOO_MANY_SESSIONS,
            max = MAX_SESSIONS
        )));
    }
    let identity = crate::log_upload::identity_of(daemon).ok_or_else(|| {
        Error::Unavailable(muster_agent::display!(daemon_errors::DAEMON_STOPPING))
    })?;
    let state =
        muster_logs::collect::State::load(&daemon.config.dir.join(crate::log_upload::STATE));
    let redactor = report::redactor(state.salt_bytes().unwrap_or_default(), &identity.names);
    let mut files = Vec::new();
    if logs && let Some(dir) = muster_paths::log_dir() {
        let sources = muster_logs::collect::default_sources(&dir);
        let budgets = report::tail_budgets(&sources, report::LOG_TAIL);
        for (source, budget) in sources.iter().zip(budgets) {
            if budget == 0 {
                continue;
            }
            let Ok(text) = report::log_tail(&source.path, budget) else {
                continue;
            };
            if text.trim().is_empty() {
                continue;
            }
            let name = source
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| format!("{}.log", source.stream));
            files.push((
                name,
                report::bounded(redactor.redact(&text), report::MAX_FILE),
            ));
        }
    }
    for (index, session) in sessions.iter().enumerate() {
        let text = redactor.redact(&render(session));
        files.push((
            format!("session-{}.md", index + 1),
            report::bounded(text, report::MAX_FILE),
        ));
    }
    if files.is_empty() {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::NOTHING_REPORT_NO_LOGS_NO_SESSIONS
        )));
    }
    let draft = Draft {
        title: String::new(),
        description: redactor.redact(description),
        files,
    };
    let id = hex::encode(rand::random::<[u8; 12]>());
    let prepared = v1::ReportPrepared {
        report: id.clone(),
        files: draft
            .files
            .iter()
            .map(|(name, text)| v1::ReportFile {
                name: name.clone(),
                bytes: text.len() as u64,
                excerpt: text.chars().take(EXCERPT).collect(),
            })
            .collect(),
        expires_unix: report::now_secs() + TTL.as_secs(),
    };
    let mut held = HELD_REPORTS.lock().unwrap();
    held.retain(|_, h| h.at.elapsed() < TTL);
    while held.len() >= HELD {
        let Some(oldest) = held
            .iter()
            .min_by_key(|(_, h)| h.at)
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        held.remove(&oldest);
    }
    held.insert(
        id,
        Held {
            caller,
            draft,
            at: Instant::now(),
        },
    );
    Ok(prepared)
}

/// Signs and sends a prepared report, once.
pub(crate) async fn submit(
    daemon: &Daemon,
    caller: String,
    request: &v1::ReportSubmitRequest,
) -> Result<v1::ReportFiled, Error> {
    let url = daemon.config.report_url.clone().ok_or_else(|| {
        Error::Unavailable(muster_agent::display!(
            daemon_errors::PROBLEM_REPORTS_OFF_DEVICE
        ))
    })?;
    let mut draft = {
        let mut held = HELD_REPORTS.lock().unwrap();
        match held.get(&request.report) {
            Some(h) if h.caller == caller && h.at.elapsed() < TTL => {}
            _ => {
                return Err(Error::NotFound(muster_agent::display!(
                    daemon_errors::REPORT_EXPIRED_PREPARE_AGAIN
                )));
            }
        }
        held.remove(&request.report).expect("checked above").draft
    };
    let identity = crate::log_upload::identity_of(daemon).ok_or_else(|| {
        Error::Unavailable(muster_agent::display!(daemon_errors::DAEMON_STOPPING))
    })?;
    let state =
        muster_logs::collect::State::load(&daemon.config.dir.join(crate::log_upload::STATE));
    let redactor = report::redactor(state.salt_bytes().unwrap_or_default(), &identity.names);
    draft.title = redactor.redact(&request.title);
    let body =
        tokio::task::spawn_blocking(move || report::seal(&draft, &identity, report::now_secs()))
            .await
            .map_err(|e| Error::Unavailable(e.to_string().into()))?
            .map_err(|e| Error::Invalid(e.into()))?;
    let filed = report::submit(&url, body)
        .await
        .map_err(|e| Error::Unavailable(e.into()))?;
    log::info!("problem report {} filed", filed.id);
    Ok(v1::ReportFiled {
        issue_url: filed.issue_url,
    })
}

/// A session as Markdown: who said what, tool calls and results shortened.
fn render(session: &Session) -> String {
    let mut out = format!(
        "# Session {} ({})\n\n{} messages, newest last.\n",
        short(&session.id),
        session.provider,
        session.messages.len()
    );
    for m in &session.messages {
        let when = time(m.ts_unix);
        match m.kind.as_str() {
            "tool_call" => {
                let status = if m.tool_status.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", m.tool_status)
                };
                out.push_str(&format!(
                    "\n**Tool call** `{}`{status} · {when}\n\n",
                    m.tool_name
                ));
                fence(&mut out, &clip(&m.text, TOOL_TEXT));
            }
            "tool_result" => {
                out.push_str(&format!("\n**Tool result** `{}` · {when}\n\n", m.tool_name));
                fence(&mut out, &clip(&m.text, TOOL_TEXT));
            }
            "turn_summary" => {
                if let Some(u) = &m.usage {
                    out.push_str(&format!(
                        "\n_Turn ended · {} · {} in / {} out tokens_\n",
                        u.model, u.input_tokens, u.output_tokens
                    ));
                }
            }
            "work" => {
                if let Some(w) = &m.work {
                    out.push_str(&format!("\n_{} work records collapsed_\n", w.count));
                }
            }
            _ => {
                let who = match (m.role.as_str(), m.phase.as_str()) {
                    (_, "reasoning") => "Reasoning".to_string(),
                    ("user", _) => "User".to_string(),
                    ("assistant", _) => "Assistant".to_string(),
                    (role, _) => role.to_string(),
                };
                out.push_str(&format!("\n## {who} · {when}\n\n{}\n", m.text.trim_end()));
            }
        }
    }
    out
}

fn short(id: &str) -> &str {
    id.get(..12).unwrap_or(id)
}

fn clip(text: &str, chars: usize) -> String {
    let count = text.chars().count();
    if count <= chars {
        return text.to_string();
    }
    let kept: String = text.chars().take(chars).collect();
    format!("{kept}\n… ({} more characters)", count - chars)
}

/// Fences `text` with more backticks than it contains in a row.
fn fence(out: &mut String, text: &str) {
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let ticks = "`".repeat(longest.max(2) + 1);
    out.push_str(&format!("{ticks}\n{}\n{ticks}\n", text.trim_end()));
}

fn time(unix: u64) -> String {
    i64::try_from(unix)
        .ok()
        .filter(|&secs| secs > 0)
        .and_then(|secs| chrono::DateTime::from_timestamp(secs, 0))
        .map_or_else(
            || "time unknown".into(),
            |t| t.format("%Y-%m-%d %H:%M UTC").to_string(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(role: &str, kind: &str, text: &str) -> v1::AgentMessage {
        v1::AgentMessage {
            role: role.into(),
            kind: kind.into(),
            text: text.into(),
            ts_unix: 1_794_528_000,
            tool_name: if kind.starts_with("tool") {
                "Bash".into()
            } else {
                String::new()
            },
            ..Default::default()
        }
    }

    #[test]
    fn sessions_render_as_markdown_with_tools_fenced() {
        let session = Session {
            provider: "claude".into(),
            id: "0123456789abcdef".into(),
            messages: vec![
                message("user", "text", "Why does the fixture build fail?"),
                message("assistant", "tool_call", "cargo build ```weird```"),
                message("tool", "tool_result", &"x".repeat(TOOL_TEXT + 10)),
                message("assistant", "text", "It needs a clean."),
            ],
        };
        let text = render(&session);
        assert!(text.starts_with("# Session 0123456789ab (claude)"));
        assert!(
            text.contains("## User · 2026-11-13 00:00 UTC\n\nWhy does the fixture build fail?")
        );
        assert!(text.contains("**Tool call** `Bash`"));
        assert!(text.contains("````\ncargo build ```weird```\n````"));
        assert!(text.contains("… (10 more characters)"));
        assert!(text.ends_with("## Assistant · 2026-11-13 00:00 UTC\n\nIt needs a clean.\n"));
    }
}
