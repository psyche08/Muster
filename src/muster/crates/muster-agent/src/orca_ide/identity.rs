//! Orca's record of which agent conversation each of its terminal agents
//! is (ADR 0446): `agent-hooks/agent-identities.db` in the app's data
//! directory. Orca writes one link per agent conversation the first time
//! its hooks report one, naming the conversation by the agent's own id
//! (the Codex thread id, the Claude Code session id) and by the session
//! id Orca minted for it. No runtime call answers that question, so this
//! is where Muster learns which of its Codex and Claude Code sessions run
//! in an Orca terminal.
//!
//! The file is opened read-only and `query_only`, never `immutable` (Orca
//! writes it in WAL mode), and a schema newer than the one this reader was
//! verified against is refused, not guessed at. Only links of this Mac's
//! own terminals are read: the host is `local`, no WSL distribution, and
//! no transcript locator (Codex and Claude Code links carry none).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::Error;

/// The record inside Orca's data directory.
pub const DB: &str = "agent-hooks/agent-identities.db";

/// `PRAGMA user_version` this reader was verified against (Orca 1.4.297).
pub const VERIFIED_VERSION: i64 = 1;

/// The agents whose terminal conversations Muster lists as its own
/// sessions, by the name Orca's record gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Agent {
    Codex,
    Claude,
}

impl Agent {
    pub fn of(name: &str) -> Option<Self> {
        match name {
            "codex" => Some(Agent::Codex),
            "claude" => Some(Agent::Claude),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Agent::Codex => "codex",
            Agent::Claude => "claude",
        }
    }
}

/// One agent conversation Orca knows by its own session id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub agent: Agent,
    /// The agent's own conversation id.
    pub native: String,
}

pub fn path(home: &Path) -> PathBuf {
    home.join(DB)
}

fn io(error: rusqlite::Error) -> Error {
    Error::Io(error.to_string())
}

fn open(db: &Path) -> Result<Connection, Error> {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(io)?;
    conn.busy_timeout(Duration::from_millis(250)).map_err(io)?;
    conn.execute_batch("PRAGMA query_only=ON;").map_err(io)?;
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(io)?;
    if version != VERIFIED_VERSION {
        return Err(Error::Unavailable(crate::display!(
            agent_errors::ORCA_IDENTITY_VERSION,
            version = version,
            verified = VERIFIED_VERSION
        )));
    }
    Ok(conn)
}

/// The conversations behind `sessions`, Orca session ids as Orca's record
/// stores them (bare, without the `orca_session_id:` prefix). A session
/// with no local Codex or Claude Code link is left out; so is one linked to
/// more than one conversation, which this reader cannot tell apart.
pub fn links(db: &Path, sessions: &[&str]) -> Result<HashMap<String, Link>, Error> {
    let mut found = HashMap::new();
    if sessions.is_empty() {
        return Ok(found);
    }
    let conn = open(db)?;
    let mut statement = conn
        .prepare_cached(
            "SELECT agent, provider_session_id FROM provider_links
             WHERE orca_session_id = ?1 AND execution_host = 'local'
               AND wsl_distro = '' AND locator = ''
             LIMIT 2",
        )
        .map_err(io)?;
    for session in sessions {
        let rows: Vec<(String, String)> = statement
            .query_map([session], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(io)?
            .collect::<Result<_, _>>()
            .map_err(io)?;
        let [(agent, native)] = rows.as_slice() else {
            continue;
        };
        let Some(agent) = Agent::of(agent) else {
            continue;
        };
        if native.is_empty() || native.len() > 256 {
            continue;
        }
        found.insert(
            (*session).to_owned(),
            Link {
                agent,
                native: native.clone(),
            },
        );
    }
    Ok(found)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A record shaped as Orca 1.4.297 creates it, under `home`.
    pub(crate) fn record(home: &Path) -> PathBuf {
        let db = path(home);
        std::fs::create_dir_all(db.parent().unwrap()).unwrap();
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE identities (orca_session_id TEXT PRIMARY KEY,
                 agent TEXT NOT NULL, created_at INTEGER NOT NULL);
             CREATE TABLE provider_links (execution_host TEXT NOT NULL,
                 wsl_distro TEXT NOT NULL, agent TEXT NOT NULL,
                 provider_session_id TEXT NOT NULL, locator TEXT NOT NULL,
                 orca_session_id TEXT NOT NULL REFERENCES identities,
                 UNIQUE (execution_host, wsl_distro, agent, provider_session_id, locator));
             PRAGMA user_version=1;",
        )
        .unwrap();
        db
    }

    pub(crate) fn link(db: &Path, orca: &str, agent: &str, native: &str, host: &str) {
        let conn = Connection::open(db).unwrap();
        conn.execute(
            "INSERT OR IGNORE INTO identities VALUES (?1, ?2, 1)",
            [orca, agent],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO provider_links VALUES (?1, '', ?2, ?3, '', ?4)",
            [host, agent, native, orca],
        )
        .unwrap();
    }

    #[test]
    fn only_a_local_codex_or_claude_link_names_a_conversation() {
        let home = tempfile::tempdir().unwrap();
        let db = record(home.path());
        link(&db, "orca-a", "codex", "thread-a", "local");
        link(&db, "orca-b", "claude", "claude-b", "local");
        link(&db, "orca-c", "codex", "thread-c", "ssh:devbox");
        link(&db, "orca-d", "gemini", "gemini-d", "local");
        link(&db, "orca-e", "codex", "thread-e1", "local");
        link(&db, "orca-e", "codex", "thread-e2", "local");
        let found = links(
            &db,
            &["orca-a", "orca-b", "orca-c", "orca-d", "orca-e", "nobody"],
        )
        .unwrap();
        assert_eq!(
            found.get("orca-a"),
            Some(&Link {
                agent: Agent::Codex,
                native: "thread-a".into()
            })
        );
        assert_eq!(found["orca-b"].agent, Agent::Claude);
        assert_eq!(found.len(), 2, "{found:?}");
    }

    #[test]
    fn a_newer_record_is_refused() {
        let home = tempfile::tempdir().unwrap();
        let db = record(home.path());
        Connection::open(&db)
            .unwrap()
            .execute_batch("PRAGMA user_version=2;")
            .unwrap();
        assert!(matches!(
            links(&db, &["orca-a"]),
            Err(Error::Unavailable(_))
        ));
        assert!(links(&db, &[]).unwrap().is_empty());
    }
}
