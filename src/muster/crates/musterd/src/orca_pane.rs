//! A Codex or Claude Code CLI in one of Orca's terminals that Orca's
//! identity record does not name is found by its own process before a
//! send (ADR 0516): the one process in an Orca terminal that holds the
//! conversation, whose environment names its pane. The session is then
//! driven through Orca's terminal like one the record names, and the
//! process is checked again right before every prompt is typed.
use std::path::{Path, PathBuf};
use std::sync::Arc;

use muster_agent::AgentService;
use muster_agent::orca_ide::identity::Agent;
use muster_platform::macos::terminal_process;

/// The files a Codex CLI keeps open while a thread is loaded: its rollout
/// and the thread's writer lock beside the sessions directory.
fn codex_files(session: &str, rollout: &Path) -> Vec<PathBuf> {
    let mut files = vec![rollout.to_path_buf()];
    if let Some(home) = rollout
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "sessions"))
        .and_then(Path::parent)
        && muster_agent::viewer::is_uuid(session)
    {
        files.push(
            home.join("thread-writer-locks")
                .join(format!("{session}.lock")),
        );
    }
    files
}

/// The configuration directory of a Claude Code transcript
/// (`<config>/projects/<project>/<session>.jsonl`).
fn claude_config(transcript: &Path) -> Option<PathBuf> {
    transcript
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "projects"))
        .and_then(Path::parent)
        .map(Path::to_path_buf)
}

/// Binds `session` to the Orca pane its CLI runs in when Orca's identity
/// record does not name it. Does nothing when the session is not such a
/// CLI, Orca is not running, or no single process in an Orca terminal
/// holds it.
pub async fn adopt(agent: &Arc<AgentService>, session: &str) {
    let (agent, session) = (agent.clone(), session.to_owned());
    let _ = tokio::task::spawn_blocking(move || {
        // Reads Orca's identity record, a database.
        let Some((kind, transcript, home, bridge)) = agent.unnamed_terminal_cli(&session) else {
            return;
        };
        let (files, pid, config) = match kind {
            Agent::Codex => (codex_files(&session, &transcript), None, None),
            Agent::Claude => {
                let Some(config) = claude_config(&transcript) else {
                    return;
                };
                let Some(pid) = terminal_process::claude_cli_pid(&config, &session) else {
                    return;
                };
                (Vec::new(), Some(pid), Some(config))
            }
            Agent::Dsh => return,
        };
        let Some(process) = terminal_process::orca_pane_process(&home, &files, pid) else {
            log::info!(
                target: "agent",
                "Terminal route: no Orca terminal process holds {} session {}",
                kind.as_str(),
                session.chars().take(8).collect::<String>()
            );
            return;
        };
        let check = {
            let (process, session) = (process.clone(), session.clone());
            Arc::new(move || {
                terminal_process::pane_process_check(&home, &process, &files)?;
                // A Claude Code CLI can move to another conversation in
                // the same process (`/resume`, `/clear`).
                if let Some(config) = &config
                    && terminal_process::claude_cli_pid(config, &session) != Some(process.pid)
                {
                    return Err("the CLI in the Orca terminal moved to another conversation".into());
                }
                Ok(())
            }) as muster_agent::orca_ide::live::PaneCheck
        };
        bridge.adopt(&agent, &session, process, check);
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_codex_thread_is_held_through_its_rollout_and_writer_lock() {
        let rollout = Path::new(
            "/h/.codex/sessions/2026/12/16/rollout-2026-12-16T09-00-00-01a27e18-6bb6-7551-93f2-c508ca6af341.jsonl",
        );
        assert_eq!(
            codex_files("01a27e18-6bb6-7551-93f2-c508ca6af341", rollout),
            vec![
                rollout.to_path_buf(),
                PathBuf::from(
                    "/h/.codex/thread-writer-locks/01a27e18-6bb6-7551-93f2-c508ca6af341.lock"
                ),
            ]
        );
        // A name that is not a thread id never becomes part of a path.
        assert_eq!(codex_files("../x", rollout), vec![rollout.to_path_buf()]);
    }

    #[test]
    fn a_claude_transcript_names_its_configuration() {
        assert_eq!(
            claude_config(Path::new("/h/.claude/projects/-w/abc.jsonl")),
            Some(PathBuf::from("/h/.claude"))
        );
        assert_eq!(claude_config(Path::new("/h/abc.jsonl")), None);
    }
}
