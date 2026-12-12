//! Orca's launch settings for its terminal agents (ADR 0462): the
//! environment Orca gives each agent it starts, kept in the active
//! profile's `profile-state.db` as part of the `settings` document. Muster
//! reads one value from it, `agentDefaultEnv.claude.CLAUDE_CONFIG_DIR`, so
//! that it lists the Claude Code conversations of an Orca that keeps their
//! state in a folder of its own. Nothing else in the document is read, kept
//! or logged: other variables there can hold credentials.
//!
//! The file is opened read-only and `query_only`, never `immutable` (Orca
//! writes it in WAL mode), with one statement. There is no version gate:
//! the one value read must be an absolute path that names a directory, and
//! anything else reads as no folder.

use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde_json::Value;

use crate::Error;

/// Orca's list of profiles, in its data directory.
pub const PROFILE_INDEX: &str = "orca-profile-index.json";

/// A profile's state store, in `profiles/<id>/`.
pub const PROFILE_DB: &str = "profile-state.db";

/// The profile index is a few hundred bytes; anything much larger is not it.
const MAX_INDEX: u64 = 1 << 20;

/// The settings document is about 15 KB; anything much larger is not read.
const MAX_SETTINGS: usize = 8 << 20;

fn io(error: rusqlite::Error) -> Error {
    Error::Io(error.to_string())
}

/// The Claude Code config folder Orca starts its Claude Code agents with,
/// when its active profile sets one that exists. `Ok(None)` when Orca sets
/// none, or has no profile store.
pub fn claude_config_dir(home: &Path) -> Result<Option<PathBuf>, Error> {
    let Some(profile) = active_profile(home) else {
        return Ok(None);
    };
    let db = home.join("profiles").join(profile).join(PROFILE_DB);
    if !db.is_file() {
        return Ok(None);
    }
    let conn = open(&db)?;
    let payload: Option<String> = conn
        .query_row(
            "SELECT payload FROM profile_state_documents WHERE domain = 'settings'",
            [],
            |row| row.get(0),
        )
        .optional()
        .map_err(io)?;
    Ok(payload
        .filter(|p| p.len() <= MAX_SETTINGS)
        .and_then(|p| config_dir(&p)))
}

/// The active profile's id, when it is one plain path component.
fn active_profile(home: &Path) -> Option<String> {
    let path = home.join(PROFILE_INDEX);
    if std::fs::metadata(&path).ok()?.len() > MAX_INDEX {
        return None;
    }
    let index: Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let id = index["activeProfileId"].as_str()?;
    let plain = !id.is_empty()
        && id.len() <= 128
        && id != "."
        && id != ".."
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    plain.then(|| id.to_owned())
}

fn open(db: &Path) -> Result<Connection, Error> {
    let conn = Connection::open_with_flags(
        db,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(io)?;
    conn.busy_timeout(Duration::from_millis(250)).map_err(io)?;
    conn.execute_batch("PRAGMA query_only=ON;").map_err(io)?;
    Ok(conn)
}

/// `agentDefaultEnv.claude.CLAUDE_CONFIG_DIR` of a settings document, when
/// it is an absolute path to a directory.
fn config_dir(settings: &str) -> Option<PathBuf> {
    let settings: Value = serde_json::from_str(settings).ok()?;
    let dir = settings["agentDefaultEnv"]["claude"]["CLAUDE_CONFIG_DIR"]
        .as_str()?
        .trim();
    let dir = PathBuf::from(dir);
    (dir.is_absolute() && dir.is_dir()).then_some(dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An Orca data directory whose `profile` store holds `settings`.
    fn orca(root: &Path, profile: &str, settings: &Value) -> PathBuf {
        let home = root.join("orca");
        std::fs::create_dir_all(home.join("profiles").join(profile)).unwrap();
        std::fs::write(
            home.join(PROFILE_INDEX),
            serde_json::json!({
                "schemaVersion": 1,
                "activeProfileId": profile,
                "profiles": [{"id": profile, "kind": "local"}],
            })
            .to_string(),
        )
        .unwrap();
        let conn = Connection::open(home.join("profiles").join(profile).join(PROFILE_DB)).unwrap();
        conn.execute_batch(
            "CREATE TABLE profile_state_documents (domain TEXT PRIMARY KEY NOT NULL, \
             payload TEXT NOT NULL, domain_version INTEGER NOT NULL, revision INTEGER NOT NULL, \
             updated_at INTEGER NOT NULL, content_hash TEXT NOT NULL); \
             PRAGMA user_version = 3;",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO profile_state_documents VALUES ('settings', ?1, 1, 1, 0, '')",
            [settings.to_string()],
        )
        .unwrap();
        home
    }

    fn settings(claude: Value) -> Value {
        serde_json::json!({
            "agentDefaultArgs": {"claude": ""},
            "agentDefaultEnv": {"claude": claude, "codex": {}},
        })
    }

    #[test]
    fn reads_the_claude_config_folder_orca_launches_with() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("orca-claude");
        std::fs::create_dir(&dir).unwrap();
        let home = orca(
            temp.path(),
            "local-default",
            &settings(serde_json::json!({
                "ANTHROPIC_BASE_URL": "http://127.0.0.1:1",
                "CLAUDE_CONFIG_DIR": dir.to_str().unwrap(),
            })),
        );
        assert_eq!(claude_config_dir(&home).unwrap(), Some(dir));
    }

    #[test]
    fn no_folder_when_orca_sets_none_or_one_that_cannot_be_used() {
        let temp = tempfile::tempdir().unwrap();
        let missing = temp.path().join("missing");
        for claude in [
            serde_json::json!({}),
            serde_json::json!({"CLAUDE_CONFIG_DIR": ""}),
            serde_json::json!({"CLAUDE_CONFIG_DIR": "relative/claude"}),
            serde_json::json!({"CLAUDE_CONFIG_DIR": missing.to_str().unwrap()}),
            serde_json::json!({"CLAUDE_CONFIG_DIR": 7}),
        ] {
            let root = tempfile::tempdir().unwrap();
            let home = orca(root.path(), "local-default", &settings(claude.clone()));
            assert_eq!(claude_config_dir(&home).unwrap(), None, "{claude}");
        }
    }

    #[test]
    fn a_profile_id_that_is_not_one_plain_component_is_not_followed() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("orca-claude");
        std::fs::create_dir(&dir).unwrap();
        let home = orca(
            temp.path(),
            "local-default",
            &settings(serde_json::json!({"CLAUDE_CONFIG_DIR": dir.to_str().unwrap()})),
        );
        for id in ["", ".", "..", "../local-default", "a/b"] {
            std::fs::write(
                home.join(PROFILE_INDEX),
                serde_json::json!({"activeProfileId": id}).to_string(),
            )
            .unwrap();
            assert_eq!(claude_config_dir(&home).unwrap(), None, "{id:?}");
        }
    }

    #[test]
    fn no_profile_store_reads_nothing() {
        let temp = tempfile::tempdir().unwrap();
        assert_eq!(claude_config_dir(temp.path()).unwrap(), None);
    }
}
