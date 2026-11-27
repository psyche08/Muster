//! Orca's sessions as the service lists and shows them: catalog rows from
//! the session records and a history viewer over the journal. Read-only,
//! and independent of the runtime RPC.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::journal::{self, Cursor};
use super::store::{self, Session};
use crate::model::{Provider, SessionMeta, SessionState};
use crate::queue::QueuedMessage;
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

/// The messages Orca holds in `session`'s queue, in queue order, each with
/// the row the service shows for it. A row's id follows from the message's
/// id and revision, so an edited message is another row. `actionable`
/// offers the row's actions (send now, delete), which go through the
/// runtime interface.
pub(crate) fn queued(
    db: &Path,
    session: &str,
    actionable: bool,
) -> Result<Vec<(journal::QueuedCard, QueuedMessage)>, crate::Error> {
    let cards = journal::queued(db, session)?;
    Ok(cards
        .into_iter()
        .enumerate()
        .map(|(position, card)| {
            let token = format!("{session}\0{}\0{}", card.message_id, card.revision);
            let row = QueuedMessage::held(
                super::PROVIDER,
                position,
                &card.message_id,
                &token,
                card.text.clone(),
                actionable,
            );
            (card, row)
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
    /// Runs after each page is read and before it is recorded.
    #[cfg(test)]
    after_page: Option<Box<dyn FnMut() + Send>>,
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
            #[cfg(test)]
            after_page: None,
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
            #[cfg(test)]
            if let Some(hook) = &mut self.after_page {
                hook();
            }
            if page.epoch != self.epoch {
                if self.after.is_some() {
                    polled.messages.truncate(start);
                    return Ok(false);
                }
                self.epoch = page.epoch.clone();
            }
            for item in &page.items {
                polled.messages.extend(journal::messages(item));
            }
            // What is recorded is what this read returned, rows it left
            // out included, and never a later state of the store: a row
            // revised after the read then fails the next poll's check.
            self.read.0 += page.rows as i64;
            self.read.1 += page.revisions;
            if page.last.is_some() {
                self.after = page.last;
            }
            if page.rows < journal::MAX_PAGE {
                break;
            }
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
    fn queued_messages_are_rows_only_the_control_route_can_act_on() {
        use crate::provider::AppDriver;
        let dir = tempfile::tempdir().unwrap();
        let db = new_store(dir.path());
        add_record(&db, SESSION, &chat());
        add_item(&db, SESSION, "item-1", 1, 1, "one");
        let conn = rusqlite::Connection::open(&db).unwrap();
        let card = |id: &str, revision: i64, position: f64, text: &str| {
            conn.execute(
                "INSERT OR REPLACE INTO journal_queue_cards
                    (session_id, epoch, message_id, revision, state, position, payload_json)
                 VALUES (?1, 'epoch-1', ?2, ?3, 'waiting', ?4, ?5)",
                params![
                    SESSION,
                    id,
                    revision,
                    position,
                    serde_json::json!({"body": text}).to_string()
                ],
            )
            .unwrap();
        };
        card("q-2", 1, 2.0, "then the docs");
        card("q-1", 1, 1.0, "run the tests");
        let found = scan(&db).unwrap();
        let discovered = &found[0];
        let rows = |rpc: bool| {
            let control = if rpc {
                crate::orca_ide::Switch::on()
            } else {
                crate::orca_ide::Switch::default()
            };
            let config = crate::AgentConfig {
                orca: crate::orca_ide::Settings {
                    home: None,
                    control,
                },
                ..Default::default()
            };
            let mut reader = crate::queue::Reader::default();
            let rows = crate::orca_ide::DRIVER.queued(&config, &mut reader, discovered);
            rows.unwrap()
        };

        // Listed in queue order; without the control route nothing is
        // offered on a row.
        let listed = rows(false);
        let texts: Vec<&str> = listed.iter().map(|row| row.text.as_str()).collect();
        assert_eq!(texts, ["run the tests", "then the docs"]);
        let shown = listed[0].interaction(SESSION);
        assert_eq!(shown.kind, crate::queue::KIND);
        assert!(shown.options.is_empty());
        let offered = rows(true);
        assert_eq!(offered[0].id, listed[0].id);
        assert_eq!(
            offered[0].interaction(SESSION).options,
            [crate::queue::SEND_NOW, crate::queue::DELETE]
        );

        // An edited message is another row; the others keep theirs.
        card("q-1", 2, 1.0, "run all the tests");
        let edited = rows(true);
        assert_ne!(edited[0].id, offered[0].id);
        assert_eq!(edited[1].id, offered[1].id);
        assert_eq!(queued(&db, SESSION, true).unwrap()[0].0.message_id, "q-1");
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

    #[test]
    fn a_row_revised_right_after_it_was_read_is_shown_on_the_next_poll() {
        let dir = tempfile::tempdir().unwrap();
        let db = new_store(dir.path());
        add_record(&db, SESSION, &chat());
        add_item(&db, SESSION, "item-1", 1, 1, "one");
        let mut viewer = OrcaViewer::open(&scan(&db).unwrap()[0]);
        // Orca revises the row in place between the read and its record.
        let writer = db.clone();
        let mut once = true;
        viewer.after_page = Some(Box::new(move || {
            if std::mem::take(&mut once) {
                add_item(&writer, SESSION, "item-1", 2, 1, "one, revised");
            }
        }));

        let first = viewer.poll().unwrap();
        assert!(!first.reset);
        assert_eq!(first.messages.len(), 1);
        assert_eq!(first.messages[0].text, "one");

        let second = viewer.poll().unwrap();
        assert!(second.reset);
        assert_eq!(second.messages.len(), 1);
        assert_eq!(second.messages[0].text, "one, revised");
        assert!(viewer.poll().unwrap().messages.is_empty());
    }

    #[test]
    fn a_full_page_with_a_row_that_does_not_parse_is_read_to_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let db = new_store(dir.path());
        add_record(&db, SESSION, &chat());
        let total = journal::MAX_PAGE as i64 + 3;
        for n in 1..=total {
            add_item(
                &db,
                SESSION,
                &format!("item-{n}"),
                1,
                n,
                &format!("text {n}"),
            );
        }
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute(
                "UPDATE journal_items SET payload_json = 'not json' WHERE item_id = 'item-7'",
                [],
            )
            .unwrap();
        let mut viewer = OrcaViewer::open(&scan(&db).unwrap()[0]);

        let first = viewer.poll().unwrap();
        assert!(!first.reset);
        assert_eq!(first.messages.len(), total as usize - 1);
        assert_eq!(first.messages.last().unwrap().text, format!("text {total}"));
        // The row left out is part of what was read: nothing looks changed.
        let second = viewer.poll().unwrap();
        assert!(!second.reset);
        assert!(second.messages.is_empty());
    }
}
