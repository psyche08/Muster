//! Codex Desktop's global state (ADR 0416), read-only.
//!
//! Codex 26.1201 keeps it in `.codex-global-state.sqlite`, one table
//! `settings(scope, key, value)` whose values are JSON text. Scope `global`
//! holds what `.codex-global-state.json` kept at its top level
//! (`local-projects`, `queued-follow-ups`, `thread-project-assignments`…);
//! scope `atom` holds one row per persisted atom (the JSON's
//! `electron-persisted-atom-state`); scope `electron-owner-atoms:<owner>`
//! holds one owner's atoms (the JSON's top-level key of that name). Older
//! installs have only the JSON, and the app stops writing it once it has
//! the SQLite store.
//!
//! The SQLite store wins: the JSON is read for a scope only when the store
//! is absent or holds no row in that scope (not yet migrated), so a value
//! the app deleted after migrating never comes back from the stale JSON.
//! Neither file is ever written; the store is opened read-only and waits
//! briefly for the app's own writes.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::{Map, Value};

use crate::Error;

/// The SQLite store under the Codex home.
pub const SQLITE: &str = ".codex-global-state.sqlite";
/// The JSON file older installs keep, and newer ones no longer write.
pub const JSON: &str = ".codex-global-state.json";
/// The most either store may hold for one read.
const LIMIT: u64 = 16 << 20;
/// How long a read waits for the app to finish writing the store.
const BUSY: Duration = Duration::from_millis(250);

/// Where a value lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope<'a> {
    /// The app's settings (the JSON's top-level keys).
    Global,
    /// Persisted atoms (the JSON's `electron-persisted-atom-state`).
    Atom,
    /// One owner's atoms (`electron-owner-atoms:<owner>`).
    Owner(&'a str),
}

impl Scope<'_> {
    fn name(self) -> String {
        match self {
            Scope::Global => "global".into(),
            Scope::Atom => "atom".into(),
            Scope::Owner(owner) => format!("electron-owner-atoms:{owner}"),
        }
    }

    /// The object of the JSON file that holds this scope's values.
    fn in_json(self, state: &Value) -> &Value {
        match self {
            Scope::Global => state,
            Scope::Atom => &state["electron-persisted-atom-state"],
            Scope::Owner(owner) => &state[format!("electron-owner-atoms:{owner}")],
        }
    }
}

/// Which keys of a scope to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key<'a> {
    Exact(&'a str),
    /// Every key that starts with this (an owner-qualified value such as
    /// `electron-owner-value:selected-project:<owner>`).
    Prefix(&'a str),
}

impl Key<'_> {
    fn matches(self, key: &str) -> bool {
        match self {
            Key::Exact(name) => key == name,
            Key::Prefix(prefix) => key.starts_with(prefix),
        }
    }
}

/// The files the state may live in, for change watches: the SQLite store,
/// its write-ahead log and the JSON.
pub fn files(home: &Path) -> [PathBuf; 3] {
    [
        home.join(SQLITE),
        home.join(format!("{SQLITE}-wal")),
        home.join(JSON),
    ]
}

/// Whether the home has either store.
pub fn exists(home: &Path) -> bool {
    home.join(SQLITE).is_file() || home.join(JSON).is_file()
}

/// What identifies the stores' contents between reads: each file's
/// modification time and length, and the SQLite store's change counter
/// (a write may keep both the time and the page-rounded length).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stamp {
    files: [Option<(SystemTime, u64)>; 3],
    counter: Option<[u8; 4]>,
}

impl Stamp {
    /// Neither store exists.
    pub fn is_empty(&self) -> bool {
        self.files.iter().all(Option::is_none)
    }
}

pub fn stamp(home: &Path) -> Stamp {
    let files = files(home).map(|path| {
        let meta = std::fs::metadata(path).ok()?;
        Some((
            meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            meta.len(),
        ))
    });
    // The database header's file change counter (bytes 24..28).
    let counter = files[0].and_then(|_| {
        use std::io::{Read, Seek, SeekFrom};
        let mut file = std::fs::File::open(home.join(SQLITE)).ok()?;
        let mut counter = [0; 4];
        file.seek(SeekFrom::Start(24)).ok()?;
        file.read_exact(&mut counter).ok()?;
        Some(counter)
    });
    Stamp { files, counter }
}

/// The values of `keys` in `scope`, by key; a key neither store has is
/// absent. Fails when a store exists but cannot be read (locked past the
/// wait, malformed, over the read limit): the stale JSON never stands in
/// for a store that exists.
pub fn read(home: &Path, scope: Scope<'_>, keys: &[Key<'_>]) -> Result<Map<String, Value>, Error> {
    let sqlite = home.join(SQLITE);
    if sqlite.is_file()
        && let Some(values) = from_sqlite(&sqlite, scope, keys)?
    {
        return Ok(values);
    }
    from_json(&home.join(JSON), scope, keys)
}

/// One value of the app's settings, the JSON's top-level `key`. `None` also
/// when the state cannot be read.
pub fn global(home: &Path, key: &str) -> Option<Value> {
    read(home, Scope::Global, &[Key::Exact(key)])
        .ok()?
        .remove(key)
}

/// One persisted atom. `None` also when the state cannot be read.
pub fn atom(home: &Path, key: &str) -> Option<Value> {
    read(home, Scope::Atom, &[Key::Exact(key)])
        .ok()?
        .remove(key)
}

fn unreadable(_: rusqlite::Error) -> Error {
    Error::Unavailable(crate::display!(
        agent_errors::CANNOT_READ_CODEX_GLOBAL_STATE
    ))
}

fn malformed() -> Error {
    Error::Unavailable(crate::display!(
        agent_errors::CODEX_GLOBAL_STATE_FORMAT_UNAVAILABLE
    ))
}

fn too_large() -> Error {
    Error::Unavailable(crate::display!(
        agent_errors::CODEX_GLOBAL_STATE_EXCEEDS_READ_LIMIT
    ))
}

/// The scope's values in the SQLite store; `None` when the store has no
/// settings table or no row in the scope yet.
fn from_sqlite(
    path: &Path,
    scope: Scope<'_>,
    keys: &[Key<'_>],
) -> Result<Option<Map<String, Value>>, Error> {
    let mut db = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(unreadable)?;
    db.busy_timeout(BUSY).map_err(unreadable)?;
    // One snapshot for the key list and the values.
    let tx = db.transaction().map_err(unreadable)?;
    let table: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='settings'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(unreadable)?;
    if table.is_none() {
        return Ok(None);
    }
    let scope = scope.name();
    let present: Vec<String> = {
        let mut query = tx
            .prepare("SELECT key FROM settings WHERE scope=?1 LIMIT 100001")
            .map_err(unreadable)?;
        query
            .query_map([&scope], |row| row.get(0))
            .map_err(unreadable)?
            .collect::<Result<_, _>>()
            .map_err(unreadable)?
    };
    if present.is_empty() {
        return Ok(None);
    }
    if present.len() > 100_000 {
        return Err(too_large());
    }
    let mut query = tx
        .prepare(
            "SELECT length(CAST(value AS BLOB)), \
             CASE WHEN length(CAST(value AS BLOB)) <= ?3 THEN value END \
             FROM settings WHERE scope=?1 AND key=?2",
        )
        .map_err(unreadable)?;
    let mut values = Map::new();
    let mut total = 0u64;
    for key in present
        .into_iter()
        .filter(|key| keys.iter().any(|k| k.matches(key)))
    {
        let (len, text): (i64, Option<String>) = query
            .query_row((&scope, &key, LIMIT as i64), |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .map_err(unreadable)?;
        total += len.max(0) as u64;
        let text = text.filter(|_| total <= LIMIT).ok_or_else(too_large)?;
        values.insert(key, serde_json::from_str(&text).map_err(|_| malformed())?);
    }
    Ok(Some(values))
}

/// The scope's values in the JSON file; none when it does not exist.
fn from_json(path: &Path, scope: Scope<'_>, keys: &[Key<'_>]) -> Result<Map<String, Value>, Error> {
    let meta = match std::fs::metadata(path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(_) => {
            return Err(Error::Unavailable(crate::display!(
                agent_errors::CANNOT_READ_CODEX_GLOBAL_STATE
            )));
        }
    };
    if meta.len() > LIMIT {
        return Err(too_large());
    }
    let bytes = std::fs::read(path).map_err(|_| {
        Error::Unavailable(crate::display!(
            agent_errors::CANNOT_READ_CODEX_GLOBAL_STATE
        ))
    })?;
    let state: Value = serde_json::from_slice(&bytes).map_err(|_| malformed())?;
    if !state.is_object() {
        return Err(malformed());
    }
    Ok(scope
        .in_json(&state)
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(key, _)| keys.iter().any(|k| k.matches(key)))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect())
}

/// Synthetic homes in either store's format, for tests here and in the
/// modules that read the state.
#[cfg(test)]
pub(crate) mod fixture {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Backend {
        /// `.codex-global-state.json` only (an older install).
        Json,
        /// `.codex-global-state.sqlite` only (Codex 26.1201 and later).
        Sqlite,
    }

    impl Backend {
        pub const ALL: [Backend; 2] = [Backend::Json, Backend::Sqlite];

        /// Writes `state`, shaped like the JSON file, in this format; the
        /// SQLite store gets the rows Codex migrates it into. Replaces
        /// whatever the store held.
        pub fn write(self, home: &Path, state: &Value) {
            match self {
                Backend::Json => std::fs::write(home.join(JSON), state.to_string()).unwrap(),
                Backend::Sqlite => write_sqlite(home, state),
            }
        }
    }

    pub fn write_sqlite(home: &Path, state: &Value) {
        let db = Connection::open(home.join(SQLITE)).unwrap();
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS settings (scope TEXT NOT NULL, key TEXT NOT NULL, \
             value TEXT NOT NULL, PRIMARY KEY (scope, key)) WITHOUT ROWID; DELETE FROM settings;",
        )
        .unwrap();
        let insert = |scope: &str, key: &str, value: &Value| {
            db.execute(
                "INSERT INTO settings VALUES (?1, ?2, ?3)",
                (scope, key, value.to_string()),
            )
            .unwrap();
        };
        for (key, value) in state.as_object().unwrap() {
            if key == "electron-persisted-atom-state" {
                for (atom, value) in value.as_object().unwrap() {
                    insert("atom", atom, value);
                }
                // Migrated atoms leave the old key empty.
                insert("global", key, &Value::Object(Map::new()));
            } else if key.starts_with("electron-owner-atoms:") {
                for (atom, value) in value.as_object().unwrap() {
                    insert(key, atom, value);
                }
                insert("global", key, &Value::Object(Map::new()));
            } else {
                insert("global", key, value);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{Backend, write_sqlite};
    use super::*;
    use serde_json::json;

    fn state() -> Value {
        json!({
            "local-projects": {"p": {"name": "Example", "rootPaths": ["/workspace/example"]}},
            "electron-owner-value:selected-project:0a1b": {"type": "local", "projectId": "p"},
            "electron-persisted-atom-state": {"draft:one": {"text": "Draft text"}},
            "electron-owner-atoms:0a1b": {"panel-open": true}
        })
    }

    #[test]
    fn either_store_alone_answers_every_scope() {
        for backend in Backend::ALL {
            let dir = tempfile::tempdir().unwrap();
            assert!(!exists(dir.path()));
            assert!(stamp(dir.path()).is_empty());
            assert!(
                read(dir.path(), Scope::Global, &[Key::Exact("local-projects")])
                    .unwrap()
                    .is_empty()
            );
            backend.write(dir.path(), &state());
            assert!(exists(dir.path()), "{backend:?}");
            assert_eq!(
                global(dir.path(), "local-projects").unwrap()["p"]["name"],
                "Example",
                "{backend:?}"
            );
            assert_eq!(atom(dir.path(), "draft:one").unwrap()["text"], "Draft text");
            assert_eq!(atom(dir.path(), "absent"), None);
            let owner = read(
                dir.path(),
                Scope::Owner("0a1b"),
                &[Key::Exact("panel-open")],
            )
            .unwrap();
            assert_eq!(owner["panel-open"], true, "{backend:?}");
            let selected = read(
                dir.path(),
                Scope::Global,
                &[
                    Key::Prefix("electron-owner-value:selected-project:"),
                    Key::Exact("absent"),
                ],
            )
            .unwrap();
            assert_eq!(
                selected.keys().collect::<Vec<_>>(),
                ["electron-owner-value:selected-project:0a1b"]
            );
        }
    }

    #[test]
    fn the_sqlite_store_wins_over_the_stale_json() {
        let dir = tempfile::tempdir().unwrap();
        Backend::Json.write(dir.path(), &state());
        let mut current = state();
        current["local-projects"]["p"]["name"] = json!("Renamed");
        // The app deleted the draft after migrating: the JSON still has it.
        current["electron-persisted-atom-state"] = json!({"draft:two": {"text": "Newer"}});
        current
            .as_object_mut()
            .unwrap()
            .remove("electron-owner-value:selected-project:0a1b");
        write_sqlite(dir.path(), &current);
        assert_eq!(
            global(dir.path(), "local-projects").unwrap()["p"]["name"],
            "Renamed"
        );
        assert_eq!(atom(dir.path(), "draft:one"), None);
        assert_eq!(atom(dir.path(), "draft:two").unwrap()["text"], "Newer");
        assert_eq!(
            global(dir.path(), "electron-owner-value:selected-project:0a1b"),
            None
        );
        // A scope the store does not hold yet still comes from the JSON.
        let owner = read(dir.path(), Scope::Owner("ffff"), &[Key::Prefix("")]).unwrap();
        assert!(owner.is_empty());
        let mut json_only = state();
        json_only["electron-owner-atoms:ffff"] = json!({"only-in-json": 1});
        Backend::Json.write(dir.path(), &json_only);
        let owner = read(dir.path(), Scope::Owner("ffff"), &[Key::Prefix("")]).unwrap();
        assert_eq!(owner["only-in-json"], 1);
    }

    #[test]
    fn an_unready_or_unreadable_store_is_never_replaced_by_stale_json() {
        let dir = tempfile::tempdir().unwrap();
        Backend::Json.write(dir.path(), &state());
        // A store without its table yet is not the state.
        Connection::open(dir.path().join(SQLITE))
            .unwrap()
            .execute_batch("CREATE TABLE other(x)")
            .unwrap();
        assert_eq!(
            global(dir.path(), "local-projects").unwrap()["p"]["name"],
            "Example"
        );
        std::fs::remove_file(dir.path().join(SQLITE)).unwrap();
        write_sqlite(dir.path(), &state());
        let db = Connection::open(dir.path().join(SQLITE)).unwrap();
        db.execute(
            "UPDATE settings SET value='{' WHERE scope='global' AND key='local-projects'",
            [],
        )
        .unwrap();
        assert!(read(dir.path(), Scope::Global, &[Key::Exact("local-projects")]).is_err());
        // Other keys stay readable; the malformed one is not asked for.
        assert!(global(dir.path(), "electron-owner-value:selected-project:0a1b").is_some());
        // A writer holding the store past the wait fails the read.
        db.execute(
            "UPDATE settings SET value='{}' WHERE key='local-projects'",
            [],
        )
        .unwrap();
        db.execute_batch("BEGIN EXCLUSIVE").unwrap();
        assert!(read(dir.path(), Scope::Global, &[Key::Exact("local-projects")]).is_err());
        db.execute_batch("COMMIT").unwrap();
        assert_eq!(global(dir.path(), "local-projects"), Some(json!({})));
        // Malformed JSON fails as well, when it is the only store.
        let json = tempfile::tempdir().unwrap();
        std::fs::write(json.path().join(JSON), "not json").unwrap();
        assert!(read(json.path(), Scope::Global, &[Key::Exact("x")]).is_err());
    }

    #[test]
    fn a_rewrite_changes_the_stamp() {
        let dir = tempfile::tempdir().unwrap();
        write_sqlite(dir.path(), &json!({"queued-follow-ups": {"s": [1]}}));
        let before = stamp(dir.path());
        assert!(!before.is_empty());
        write_sqlite(dir.path(), &json!({"queued-follow-ups": {"s": [2]}}));
        assert_ne!(stamp(dir.path()), before);
        assert_eq!(
            files(dir.path()).map(|p| p.file_name().unwrap().to_string_lossy().into_owned()),
            [
                SQLITE.to_string(),
                format!("{SQLITE}-wal"),
                JSON.to_string()
            ]
        );
    }
}
