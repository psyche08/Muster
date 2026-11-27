//! Orca's sessions as the service lists and shows them: catalog rows from
//! the session records and a history viewer over the journal. Read-only,
//! and independent of the runtime RPC.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::journal::{self, Cursor};
use super::store::{self, Session};
use crate::model::{Provider, SessionMeta, SessionState};
use crate::viewer::{Discovered, Polled, Viewer};

fn time_ms(ms: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_millis(ms.max(0) as u64)
}

fn meta(session: &Session) -> SessionMeta {
    SessionMeta {
        title: session.title.clone(),
        cwd: session.directory.clone().unwrap_or_default(),
        updated_unix: (session.updated_ms.max(0) / 1000) as u64,
        archived: false,
        state: session.persisted_state(),
    }
}

/// The catalog rows of the store at `db`. Group rooms and sessions that
/// never started are left out. A store this build cannot read is an error:
/// the rows of an unverified schema are not guessed at.
pub(crate) fn scan(db: &Path) -> Result<Vec<Discovered>, crate::Error> {
    let catalog = store::sessions(db)?;
    if catalog.refused > 0 {
        log::warn!(
            target: "agent",
            "{} Orca session records have a shape this build does not read",
            catalog.refused
        );
    }
    Ok(catalog
        .sessions
        .iter()
        .filter(|session| session.listable())
        .map(|session| Discovered {
            id: session.id.clone(),
            provider: super::PROVIDER,
            // Every session shares the one store file.
            path: db.to_path_buf(),
            modified: time_ms(session.updated_ms),
            size: 0,
            archived: false,
            hidden: false,
            parent_id: None,
            relation: "",
            meta: meta(session),
            custom_title: false,
            entrypoint: None,
            launch: "",
            muster_archivable: false,
        })
        .collect())
}

/// One session's history, read from the journal a page at a time.
pub struct OrcaViewer {
    db: PathBuf,
    session: String,
    meta: SessionMeta,
    state: SessionState,
    epoch: String,
    after: Option<Cursor>,
    /// The count and revision sum of the rows read so far. Orca revises a
    /// row in place; when the rows already read no longer add up to this,
    /// what was shown is void.
    read: (i64, i64),
}

impl OrcaViewer {
    pub fn open(discovered: &Discovered) -> Self {
        Self {
            db: discovered.path.clone(),
            session: discovered.id.clone(),
            meta: discovered.meta.clone(),
            state: discovered.meta.state,
            epoch: String::new(),
            after: None,
            read: (0, 0),
        }
    }

    fn forget(&mut self) {
        self.after = None;
        self.read = (0, 0);
    }

    /// Reads from the cursor to the end. `Ok(false)` means what was shown
    /// no longer stands (another epoch, or a shown row changed) and nothing
    /// was added to `polled`.
    fn append(&mut self, polled: &mut Polled) -> Result<bool, crate::Error> {
        if let Some(upto) = self.after
            && journal::prefix(&self.db, &self.session, &self.epoch, upto)? != self.read
        {
            return Ok(false);
        }
        let start = polled.messages.len();
        loop {
            let page = journal::read(&self.db, &self.session, self.after, journal::MAX_PAGE)?;
            if page.epoch != self.epoch {
                if self.after.is_some() {
                    polled.messages.truncate(start);
                    return Ok(false);
                }
                self.epoch = page.epoch.clone();
            }
            let count = page.items.len();
            for item in &page.items {
                polled.messages.extend(journal::messages(item));
                self.after = Some(item.at);
            }
            if count < journal::MAX_PAGE {
                break;
            }
        }
        // Rows the reader skipped count too, so this is asked of the store
        // and not summed from the pages.
        if let Some(upto) = self.after {
            self.read = journal::prefix(&self.db, &self.session, &self.epoch, upto)?;
        }
        Ok(true)
    }
}

fn io(error: crate::Error) -> std::io::Error {
    std::io::Error::other(error.to_string())
}

impl Viewer for OrcaViewer {
    fn provider(&self) -> Provider {
        super::PROVIDER
    }
    fn meta(&self) -> &SessionMeta {
        &self.meta
    }
    fn state(&self) -> SessionState {
        self.state
    }
    fn path(&self) -> &Path {
        &self.db
    }
    fn stamp(&self) -> std::io::Result<(SystemTime, u64)> {
        crate::catdesk::stamp(&self.db)
    }
    fn poll(&mut self) -> std::io::Result<Polled> {
        let mut polled = Polled::default();
        if !self.append(&mut polled).map_err(io)? {
            self.forget();
            polled.reset = true;
            // A second change between the two reads is taken on the next
            // poll, which starts from an empty cursor again.
            if !self.append(&mut polled).map_err(io)? {
                self.forget();
            }
        }
        if let Some(session) = store::session(&self.db, &self.session).map_err(io)? {
            let now = meta(&session);
            polled.meta_changed = now.title != self.meta.title || now.cwd != self.meta.cwd;
            if now.state != self.state {
                self.state = now.state;
                polled.state = Some(now.state);
            }
            self.meta = now;
        }
        Ok(polled)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orca_ide::store::tests::{add_record, lease, record, settled, store as new_store};
    use rusqlite::params;

    fn add_item(db: &Path, session: &str, id: &str, revision: i64, sequence: i64, text: &str) {
        let conn = rusqlite::Connection::open(db).unwrap();
        conn.execute(
            "INSERT OR REPLACE INTO journal_chat_state (session_id, workspace_id, epoch, last_sequence)
             VALUES (?1, 'ws-1', 'epoch-1', ?2)",
            params![session, sequence],
        )
        .unwrap();
        let payload = serde_json::json!({
            "itemId": id, "revision": revision, "sequence": sequence, "observedAt": 1_764_201_600_000i64,
            "body": {"kind": "message", "role": "assistant", "state": "completed",
                "blocks": [{"type": "text", "text": text}]},
        });
        conn.execute(
            "INSERT OR REPLACE INTO journal_items
                (session_id, epoch, item_id, ordinal, revision, sequence, sequence_index,
                 hidden, root, subagent_row, kind, payload_json)
             VALUES (?1, 'epoch-1', ?2, ?3, ?4, ?3, 0, 0, 1, 0, 'message', ?5)",
            params![session, id, sequence, revision, payload.to_string()],
        )
        .unwrap();
    }

    const SESSION: &str = "0f3c9a52-6d0e-4f6e-9a55-3f0c1a2b3c4d";

    fn chat() -> serde_json::Value {
        record(
            SESSION,
            lease("released", false, true, 1),
            settled("success"),
        )
    }

    #[test]
    fn the_catalog_lists_started_chats_with_their_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let db = new_store(dir.path());
        add_record(&db, SESSION, &chat());
        let rows = scan(&db).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].id, SESSION);
        assert_eq!(rows[0].path, db);
        assert_eq!(rows[0].meta.state, SessionState::Idle);
        assert!(scan(&dir.path().join("absent.db")).is_err());
    }

    #[test]
    fn a_viewer_appends_new_items_and_resets_on_a_revision() {
        let dir = tempfile::tempdir().unwrap();
        let db = new_store(dir.path());
        add_record(&db, SESSION, &chat());
        add_item(&db, SESSION, "item-1", 1, 1, "one");
        let mut viewer = OrcaViewer::open(&scan(&db).unwrap()[0]);

        let first = viewer.poll().unwrap();
        assert!(!first.reset);
        assert_eq!(first.messages.len(), 1);
        assert_eq!(first.messages[0].text, "one");

        add_item(&db, SESSION, "item-2", 1, 2, "two");
        let second = viewer.poll().unwrap();
        assert!(!second.reset);
        assert_eq!(second.messages.len(), 1);
        assert_eq!(second.messages[0].text, "two");

        assert!(viewer.poll().unwrap().messages.is_empty());

        // A revision that keeps its place in the order.
        add_item(&db, SESSION, "item-1", 2, 1, "one, revised");
        let third = viewer.poll().unwrap();
        assert!(third.reset);
        let texts: Vec<&str> = third.messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts, ["one, revised", "two"]);
        assert!(viewer.poll().unwrap().messages.is_empty());

        // A revision that moves the row to the end.
        add_item(&db, SESSION, "item-1", 3, 3, "one, moved");
        let fourth = viewer.poll().unwrap();
        assert!(fourth.reset);
        let texts: Vec<&str> = fourth.messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(texts, ["two", "one, moved"]);
        assert!(viewer.poll().unwrap().messages.is_empty());
    }
}
