//! Orca's session store, `agent-session-domain.db` in the app's data
//! directory: one `agent_session_records` row per chat session, its record a
//! JSON document. The store is opened read-only and `query_only`, is never
//! checkpointed, and every read is one statement, so Orca's own writer is
//! never held up. A store or a record newer than the versions this build
//! was verified against is refused, not guessed at.
//!
//! The record says how the last turn ended. It cannot say that a turn is
//! running now: a lease that still reads `live` after a crash looks the
//! same as a running one. [`Session::persisted_state`] therefore never
//! answers "running"; that needs the live interface.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};
use serde_json::Value;

use crate::Error;
use crate::model::SessionState;

/// The store inside the app's data directory.
pub const DB: &str = "agent-session-domain.db";

/// `PRAGMA user_version` of the store this reader was verified against
/// (Orca 1.4.278).
pub const VERIFIED_STORE_VERSION: i64 = 2;

/// `schemaVersion` of a session record this reader was verified against.
pub const VERIFIED_RECORD_VERSION: i64 = 2;

/// Session ids with this prefix are bot group rooms, not agent sessions.
const GROUP_ROOM: &str = "bot-group-";

/// `~/Library/Application Support/orca`, when its store exists.
pub fn home() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let dir = std::env::home_dir()?.join("Library/Application Support/orca");
    dir.join(DB).is_file().then_some(dir)
}

fn io(error: rusqlite::Error) -> Error {
    Error::Io(error.to_string())
}

/// Opens the store for reading only. Never `immutable=1`: Orca writes this
/// WAL database while it is read.
pub(crate) fn open(db: &Path) -> Result<Connection, Error> {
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
    if version > VERIFIED_STORE_VERSION {
        return Err(Error::Unavailable(crate::display!(
            agent_errors::ORCA_STORE_VERSION,
            version = version,
            verified = VERIFIED_STORE_VERSION
        )));
    }
    Ok(conn)
}

/// What the record's lease proves about the process that ran the session,
/// by Orca's own adjudication rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lease {
    /// A process holds the session, as far as the record knows.
    Live,
    /// The process is known to have ended.
    Exited,
    /// No process ever held it.
    NeverAcquired,
    /// The record does not settle it.
    Unverifiable,
}

fn lease_of(lease: &Value) -> Lease {
    let claim = lease["claimStatus"].as_str().unwrap_or_default();
    let owner = !lease["ownerProcess"].is_null();
    let handoff = !lease["handoffStage"].is_null();
    let reserved = !lease["reservedSpawnToken"].is_null();
    let death = !lease["deathEvidence"].is_null();
    let unreconciled = lease["unreconciled"].as_bool().unwrap_or(true);
    if !unreconciled && !handoff && claim == "live" && owner {
        Lease::Live
    } else if claim == "released" && !owner && !reserved && !handoff && death {
        Lease::Exited
    } else if claim == "released"
        && !owner
        && !reserved
        && !handoff
        && !death
        && lease["runtimeFence"].as_i64() == Some(1)
    {
        Lease::NeverAcquired
    } else {
        Lease::Unverifiable
    }
}

/// How the session's last turn stood when the record was written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LastTurn {
    /// The turn had not settled.
    pub open: bool,
    /// `success`, `failure`, `cancellation`, `superseded`, `interruption`,
    /// `unconfirmed`, or empty when the record does not say.
    pub outcome: String,
    pub at_ms: i64,
}

/// One chat session as its record describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// Orca's session id.
    pub id: String,
    /// The agent Orca runs in it (`claude`, `codex`, ...).
    pub agent: String,
    pub title: String,
    pub workspace_id: String,
    pub workspace_kind: String,
    /// The directory the agent was launched in, when the record names one.
    pub directory: Option<PathBuf>,
    pub model: String,
    pub effort: String,
    pub permission_mode: String,
    pub created_ms: i64,
    pub updated_ms: i64,
    /// The agent's own session or thread id, from the newest handle link.
    pub native_id: String,
    pub lease: Lease,
    pub last_turn: Option<LastTurn>,
    /// Orca put the workspace to sleep.
    pub slept: bool,
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

impl Session {
    /// `None` for a record this build must not interpret: another id than
    /// its row, a missing or newer schema version, or no agent.
    pub fn parse(id: &str, record: &Value) -> Option<Self> {
        let version = record["schemaVersion"].as_i64()?;
        if version > VERIFIED_RECORD_VERSION || record["sessionId"].as_str() != Some(id) {
            return None;
        }
        let agent = text(&record["provider"]);
        if agent.is_empty() {
            return None;
        }
        let location = &record["location"];
        let workspace_id = text(&location["workspaceId"]);
        let directory = record["launchDirectory"]
            .as_str()
            .filter(|dir| !dir.is_empty())
            .or_else(|| {
                // A worktree's workspace id is `<repo id>::<path>`.
                workspace_id
                    .split_once("::")
                    .map(|(_, path)| path)
                    .filter(|path| path.starts_with('/'))
            })
            .map(PathBuf::from);
        let handle = record["providerHandleChain"]
            .as_array()
            .and_then(|chain| chain.last())
            .map(|link| &link["handle"]);
        let native_id = handle
            .and_then(|handle| {
                ["nativeId", "sessionId", "threadId"]
                    .iter()
                    .find_map(|key| handle[*key].as_str())
            })
            .unwrap_or_default()
            .to_owned();
        let turn = &record["lastTurn"];
        let last_turn = turn["state"].as_str().map(|state| LastTurn {
            open: state != "settled",
            outcome: text(&turn["outcome"]),
            at_ms: turn["at"].as_i64().unwrap_or(0),
        });
        Some(Self {
            id: id.to_owned(),
            agent,
            title: text(&record["conversationName"]),
            workspace_kind: text(&location["workspaceKind"]),
            workspace_id,
            directory,
            model: text(&record["options"]["model"]),
            effort: text(&record["options"]["effort"]),
            permission_mode: text(&record["permissionMode"]),
            created_ms: record["createdAt"].as_i64().unwrap_or(0),
            updated_ms: record["updatedAt"].as_i64().unwrap_or(0),
            native_id,
            lease: lease_of(&record["lease"]),
            last_turn,
            slept: record["sleptAt"].as_i64().is_some_and(|at| at > 0),
        })
    }

    /// A bot group room: listed nowhere and never written to.
    pub fn group_room(&self) -> bool {
        self.id.starts_with(GROUP_ROOM)
    }

    /// Whether the session belongs in a session list: not a group room, and
    /// not a draft that never ran.
    pub fn listable(&self) -> bool {
        !self.group_room() && !(self.lease == Lease::NeverAcquired && self.last_turn.is_none())
    }

    /// The state the record alone supports. An unsettled turn under a lease
    /// that is not known to have ended is `Unknown`, never `Running`.
    pub fn persisted_state(&self) -> SessionState {
        match &self.last_turn {
            Some(turn) if turn.open => match self.lease {
                Lease::Exited | Lease::NeverAcquired => SessionState::Idle,
                Lease::Live | Lease::Unverifiable => SessionState::Unknown,
            },
            _ => SessionState::Idle,
        }
    }
}

/// One read of the session table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Catalog {
    /// Every record this build can interpret, group rooms and drafts
    /// included; callers filter with [`Session::listable`].
    pub sessions: Vec<Session>,
    /// Records left out: unparsable, or of a newer schema version.
    pub refused: usize,
}

/// Reads every session record. One statement, no transaction kept open.
pub fn sessions(db: &Path) -> Result<Catalog, Error> {
    let conn = open(db)?;
    let mut statement = conn
        .prepare("SELECT session_id, record_json FROM agent_session_records ORDER BY session_id")
        .map_err(io)?;
    let rows = statement
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(io)?;
    let mut catalog = Catalog::default();
    for row in rows {
        let (id, record) = row.map_err(io)?;
        match serde_json::from_str::<Value>(&record)
            .ok()
            .and_then(|record| Session::parse(&id, &record))
        {
            Some(session) => catalog.sessions.push(session),
            None => catalog.refused += 1,
        }
    }
    Ok(catalog)
}

/// One session's record, or `None` when the store has none it can read.
pub fn session(db: &Path, id: &str) -> Result<Option<Session>, Error> {
    let conn = open(db)?;
    let record: Option<String> = conn
        .query_row(
            "SELECT record_json FROM agent_session_records WHERE session_id = ?1",
            [id],
            |row| row.get(0),
        )
        .map(Some)
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(io(other)),
        })?;
    Ok(record
        .and_then(|record| serde_json::from_str::<Value>(&record).ok())
        .and_then(|record| Session::parse(id, &record)))
}

/// The most operation ids one mark is expected to have: one, and a few
/// more if a send was ever written twice.
pub const MAX_OPERATIONS: usize = 4;

/// The operation ids of the `agentSession.send` requests Orca took for
/// `session` whose id ends in `mark` (the thirty-two hex digits after the
/// dash), newest first, at most [`MAX_OPERATIONS`]. Every status is
/// returned: a row says that Orca took the operation, not what became of
/// it, and whether the message was recorded is asked of Orca for each id.
/// The table's meaning comes from Orca's installed code and one copied
/// store; it is not confirmed on a running instance (ADR 0340).
pub fn operations(db: &Path, session: &str, mark: &str) -> Result<Vec<String>, Error> {
    if mark.len() != 32 || !mark.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Ok(Vec::new());
    }
    let conn = open(db)?;
    let mut statement = conn
        .prepare(
            "SELECT operation_id FROM agent_session_command_receipts
             WHERE session_id = ?1 AND method = 'agentSession.send'
               AND substr(operation_id, -32) = ?2
             ORDER BY accepted_at DESC LIMIT ?3",
        )
        .map_err(io)?;
    let rows = statement
        .query_map(
            rusqlite::params![session, mark, MAX_OPERATIONS as i64],
            |row| row.get::<_, String>(0),
        )
        .map_err(io)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(io)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    /// Orca 1.4.278's schema, cut down to the tables and columns Muster
    /// reads. Every value in these tests is synthetic.
    pub(crate) fn store(dir: &Path) -> PathBuf {
        let db = dir.join(DB);
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA user_version=2;
             CREATE TABLE agent_session_records (session_id TEXT PRIMARY KEY, record_json TEXT NOT NULL);
             CREATE TABLE journal_chat_state (session_id TEXT PRIMARY KEY, workspace_id TEXT NOT NULL,
               epoch TEXT, last_sequence INTEGER NOT NULL DEFAULT 0);
             CREATE TABLE journal_items (session_id TEXT NOT NULL, epoch TEXT NOT NULL, item_id TEXT NOT NULL,
               ordinal INTEGER NOT NULL, revision INTEGER NOT NULL, sequence INTEGER NOT NULL,
               sequence_index INTEGER NOT NULL, hidden INTEGER NOT NULL DEFAULT 0,
               root INTEGER NOT NULL DEFAULT 1, subagent_row INTEGER NOT NULL DEFAULT 0,
               producer_agent_id TEXT, lifecycle_state TEXT, live_work INTEGER NOT NULL DEFAULT 0, kind TEXT,
               payload_json TEXT NOT NULL,
               PRIMARY KEY(session_id, epoch, item_id));
             CREATE TABLE journal_queue_cards (session_id TEXT NOT NULL, epoch TEXT NOT NULL,
               message_id TEXT NOT NULL, revision INTEGER NOT NULL, state TEXT NOT NULL,
               position REAL NOT NULL, payload_json TEXT NOT NULL,
               PRIMARY KEY(session_id, epoch, message_id));
             CREATE TABLE agent_session_command_receipts (operation_id TEXT NOT NULL,
               session_id TEXT NOT NULL, caller_key TEXT NOT NULL, method TEXT NOT NULL,
               fingerprint TEXT NOT NULL, status TEXT NOT NULL, result_json TEXT,
               rejection_json TEXT, accepted_at INTEGER NOT NULL,
               PRIMARY KEY(operation_id, caller_key));",
        )
        .unwrap();
        db
    }

    pub(crate) const IDLE: &str = "11111111-1111-4111-8111-111111111111";
    const RUNNING: &str = "22222222-2222-4222-8222-222222222222";
    const DRAFT: &str = "33333333-3333-4333-8333-333333333333";

    pub(crate) fn lease(claim: &str, owner: bool, death: bool, fence: i64) -> Value {
        json!({
            "runtimeKind": "native", "runtimeFence": fence, "handoffStage": null,
            "ownerProcess": if owner { json!({"hostId": "local", "pid": 4242}) } else { Value::Null },
            "reservedSpawnToken": null, "claimStatus": claim, "unreconciled": false,
            "deathEvidence": if death { json!({"kind": "exit-observed"}) } else { Value::Null },
        })
    }

    pub(crate) fn record(id: &str, lease: Value, last_turn: Value) -> Value {
        json!({
            "schemaVersion": 2, "sessionId": id,
            "location": {"executionHostId": "local", "wslDistro": null,
                "workspaceId": "repo-1::/Users/example/project", "workspaceKind": "git-worktree"},
            "provider": "claude", "options": {"model": "model-a", "effort": "high"},
            "permissionMode": "ask", "conversationName": "Fix the build",
            "createdAt": 1_764_201_600_000_i64, "updatedAt": 1_764_201_660_000_i64,
            "providerHandleChain": [
                {"linkId": "l1", "handle": {"provider": "claude", "sessionId": "native-old", "leafUuid": null}},
                {"linkId": "l2", "handle": {"provider": "claude", "sessionId": "native-new", "leafUuid": null}}],
            "lease": lease, "lastTurn": last_turn,
        })
    }

    pub(crate) fn add_record(db: &Path, id: &str, record: &Value) {
        Connection::open(db)
            .unwrap()
            .execute(
                "INSERT INTO agent_session_records (session_id, record_json) VALUES (?1, ?2)",
                rusqlite::params![id, record.to_string()],
            )
            .unwrap();
    }

    pub(crate) fn settled(outcome: &str) -> Value {
        json!({"state": "settled", "at": 1_764_201_660_000_i64, "outcome": outcome})
    }

    #[test]
    fn a_record_becomes_a_session() {
        let dir = tempfile::tempdir().unwrap();
        let db = store(dir.path());
        add_record(
            &db,
            IDLE,
            &record(IDLE, lease("live", true, false, 3), settled("success")),
        );
        let catalog = sessions(&db).unwrap();
        assert_eq!(catalog.refused, 0);
        let session = &catalog.sessions[0];
        assert_eq!(session.id, IDLE);
        assert_eq!(session.agent, "claude");
        assert_eq!(session.title, "Fix the build");
        assert_eq!(
            session.directory.as_deref(),
            Some(Path::new("/Users/example/project"))
        );
        assert_eq!(session.model, "model-a");
        assert_eq!(session.effort, "high");
        assert_eq!(session.permission_mode, "ask");
        assert_eq!(session.native_id, "native-new");
        assert_eq!(session.lease, Lease::Live);
        assert_eq!(session.updated_ms, 1_764_201_660_000);
        assert!(session.listable());
        assert_eq!(session.persisted_state(), SessionState::Idle);
        assert_eq!(super::session(&db, IDLE).unwrap().as_ref(), Some(session));
        assert_eq!(super::session(&db, RUNNING).unwrap(), None);
    }

    #[test]
    fn an_open_turn_is_never_reported_running() {
        let open = json!({"state": "open", "at": 1});
        let live = Session::parse(
            RUNNING,
            &record(RUNNING, lease("live", true, false, 3), open.clone()),
        );
        assert_eq!(live.unwrap().persisted_state(), SessionState::Unknown);
        let exited = Session::parse(
            RUNNING,
            &record(RUNNING, lease("released", false, true, 3), open.clone()),
        );
        let exited = exited.unwrap();
        assert_eq!(exited.lease, Lease::Exited);
        assert_eq!(exited.persisted_state(), SessionState::Idle);
        let mut torn = lease("live", true, false, 3);
        torn["unreconciled"] = json!(true);
        let torn = Session::parse(RUNNING, &record(RUNNING, torn, open)).unwrap();
        assert_eq!(torn.lease, Lease::Unverifiable);
        assert_eq!(torn.persisted_state(), SessionState::Unknown);
    }

    #[test]
    fn failed_and_interrupted_turns_are_idle_with_their_outcome() {
        for outcome in ["failure", "cancellation", "interruption"] {
            let session = Session::parse(
                IDLE,
                &record(IDLE, lease("released", false, true, 2), settled(outcome)),
            )
            .unwrap();
            assert_eq!(session.persisted_state(), SessionState::Idle);
            assert_eq!(session.last_turn.unwrap().outcome, outcome);
        }
    }

    #[test]
    fn drafts_and_group_rooms_are_not_listable() {
        let mut draft = record(DRAFT, lease("released", false, false, 1), Value::Null);
        draft.as_object_mut().unwrap().remove("lastTurn");
        let draft = Session::parse(DRAFT, &draft).unwrap();
        assert_eq!(draft.lease, Lease::NeverAcquired);
        assert!(!draft.listable());
        let room = "bot-group-44444444";
        let room = Session::parse(
            room,
            &record(room, lease("live", true, false, 2), settled("success")),
        )
        .unwrap();
        assert!(room.group_room());
        assert!(!room.listable());
    }

    #[test]
    fn a_folder_workspace_has_no_directory_unless_the_record_names_one() {
        let mut value = record(IDLE, lease("live", true, false, 2), settled("success"));
        value["location"]["workspaceId"] = json!("folder:55555555-5555-4555-8555-555555555555");
        value["location"]["workspaceKind"] = json!("folder");
        assert_eq!(Session::parse(IDLE, &value).unwrap().directory, None);
        value["launchDirectory"] = json!("/Users/example/notes");
        assert_eq!(
            Session::parse(IDLE, &value).unwrap().directory.as_deref(),
            Some(Path::new("/Users/example/notes"))
        );
    }

    #[test]
    fn newer_and_malformed_records_are_refused_one_by_one() {
        let dir = tempfile::tempdir().unwrap();
        let db = store(dir.path());
        add_record(
            &db,
            IDLE,
            &record(IDLE, lease("live", true, false, 3), settled("success")),
        );
        let mut newer = record(RUNNING, lease("live", true, false, 3), settled("success"));
        newer["schemaVersion"] = json!(3);
        add_record(&db, RUNNING, &newer);
        // A record filed under another session's id.
        add_record(
            &db,
            DRAFT,
            &record(IDLE, lease("live", true, false, 3), settled("success")),
        );
        Connection::open(&db)
            .unwrap()
            .execute(
                "INSERT INTO agent_session_records (session_id, record_json) VALUES ('x', 'not json')",
                [],
            )
            .unwrap();
        let catalog = sessions(&db).unwrap();
        assert_eq!(catalog.sessions.len(), 1);
        assert_eq!(catalog.sessions[0].id, IDLE);
        assert_eq!(catalog.refused, 3);
    }

    #[test]
    fn a_newer_store_is_refused_whole() {
        let dir = tempfile::tempdir().unwrap();
        let db = store(dir.path());
        Connection::open(&db)
            .unwrap()
            .execute_batch("PRAGMA user_version=3;")
            .unwrap();
        assert!(matches!(sessions(&db), Err(Error::Unavailable(_))));
    }

    #[test]
    fn a_recorded_send_is_found_by_the_end_of_its_operation_id() {
        let dir = tempfile::tempdir().unwrap();
        let db = store(dir.path());
        let mark = "ab".repeat(16);
        let add = |id: &str, session: &str, method: &str, at: i64| {
            Connection::open(&db)
                .unwrap()
                .execute(
                    "INSERT INTO agent_session_command_receipts
                        (operation_id, session_id, caller_key, method, fingerprint, status, accepted_at)
                     VALUES (?1, ?2, 'caller', ?3, 'f', 'accepted', ?4)",
                    rusqlite::params![id, session, method, at],
                )
                .unwrap();
        };
        assert!(operations(&db, IDLE, &mark).unwrap().is_empty());
        add(
            &format!("1764201600000-{mark}"),
            IDLE,
            "agentSession.send",
            1,
        );
        add(
            &format!("1764201600001-{mark}"),
            IDLE,
            "agentSession.cancel",
            2,
        );
        add(
            &format!("1764201600002-{mark}"),
            RUNNING,
            "agentSession.send",
            3,
        );
        add(
            &format!("1764201600003-{}", "cd".repeat(16)),
            IDLE,
            "agentSession.send",
            4,
        );
        assert_eq!(
            operations(&db, IDLE, &mark).unwrap(),
            [format!("1764201600000-{mark}")]
        );
        // A mark written twice: both ids, the newer first.
        add(
            &format!("1764201600009-{mark}"),
            IDLE,
            "agentSession.send",
            9,
        );
        assert_eq!(
            operations(&db, IDLE, &mark).unwrap(),
            [
                format!("1764201600009-{mark}"),
                format!("1764201600000-{mark}")
            ]
        );
        // Anything but thirty-two hex digits is not looked for.
        assert!(operations(&db, IDLE, "%").unwrap().is_empty());
    }

    #[test]
    fn the_store_is_opened_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let db = store(dir.path());
        let conn = open(&db).unwrap();
        assert!(
            conn.execute("DELETE FROM agent_session_records", [])
                .is_err()
        );
    }
}
