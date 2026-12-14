//! Orca's sessions as the service lists and shows them: catalog rows from
//! the session records and a history viewer over the journal. Read-only,
//! and independent of the runtime RPC.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::journal::{self, Cursor, Whose};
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

/// The prefix of a sub-agent's session id:
/// `orca-subagent:<session>:<sub-agent>`. Orca has no session for a
/// sub-agent; the id names the rows it wrote in its parent's journal.
const SUBAGENT_PREFIX: &str = "orca-subagent:";

/// The longest sub-agent id that is given a row.
const MAX_AGENT_ID: usize = 128;

fn subagent_id(session: &str, agent: &str) -> Option<String> {
    let plain = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    (plain(session) && plain(agent) && agent.len() <= MAX_AGENT_ID)
        .then(|| format!("{SUBAGENT_PREFIX}{session}:{agent}"))
}

/// The parent session and the sub-agent of an id [`subagent_id`] made.
fn subagent_of(id: &str) -> Option<(&str, &str)> {
    id.strip_prefix(SUBAGENT_PREFIX)?.split_once(':')
}

/// The catalog rows of the store at `db`. Group rooms and sessions that
/// never started are left out. A sub-agent that wrote visible rows in a
/// listed session's journal is a hidden, read-only child of that session.
/// A store this build cannot read is an error: the rows of an unverified
/// schema are not guessed at.
pub(crate) fn scan(db: &Path) -> Result<Vec<Discovered>, crate::Error> {
    let catalog = store::sessions(db)?;
    if catalog.refused > 0 {
        log::warn!(
            target: "agent",
            "{} Orca session records have a shape this build does not read",
            catalog.refused
        );
    }
    let mut rows: Vec<Discovered> = catalog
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
            launch: match session.agent.as_str() {
                "codex" => "orca-codex",
                "claude" | "claude-agent-teams" => "orca-claude",
                "dsh" => "orca-dsh",
                "orca" | "orca-agent" => "orca-agent",
                _ => "",
            },
            // Orca has no archive, so Muster keeps its own (ADR 0212): the
            // chat leaves Muster's list until Orca records it anew, and
            // nothing of Orca's is written or asked.
            muster_archivable: true,
        })
        .collect();
    let children: Vec<Discovered> = journal::subagents(db)?
        .iter()
        .filter_map(|(session, agent)| {
            let parent = rows.iter().find(|row| &row.id == session)?;
            let Some(id) = subagent_id(session, agent) else {
                log::warn!(target: "agent", "an Orca sub-agent's id is not one this build lists");
                return None;
            };
            Some(Discovered {
                id,
                hidden: true,
                parent_id: Some(session.clone()),
                relation: "subagent",
                launch: "",
                meta: SessionMeta {
                    title: format!("Subagent {agent}"),
                    // The record is the parent's; whether a sub-agent is
                    // still at work is not read from it.
                    state: SessionState::Unknown,
                    ..parent.meta.clone()
                },
                muster_archivable: false,
                ..parent.clone()
            })
        })
        .collect();
    rows.extend(children);
    Ok(rows)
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
    Ok(queue_rows(cards, session, actionable))
}
pub(super) fn queue_rows(
    cards: Vec<journal::QueuedCard>,
    session: &str,
    actionable: bool,
) -> Vec<(journal::QueuedCard, QueuedMessage)> {
    cards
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
        .collect()
}

/// One session's history, read from the journal a page at a time.
pub struct OrcaViewer {
    db: PathBuf,
    /// The session whose journal is read; a sub-agent's parent.
    session: String,
    /// The sub-agent whose rows are read; `None` for the session's own.
    producer: Option<String>,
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
        let (session, producer) = match subagent_of(&discovered.id) {
            Some((session, agent)) => (session.to_string(), Some(agent.to_string())),
            None => (discovered.id.clone(), None),
        };
        Self {
            db: discovered.path.clone(),
            session,
            producer,
            meta: discovered.meta.clone(),
            state: discovered.meta.state,
            epoch: String::new(),
            after: None,
            read: (0, 0),
            #[cfg(test)]
            after_page: None,
        }
    }

    fn whose(&self) -> Whose<'_> {
        match &self.producer {
            Some(agent) => Whose::Subagent(agent),
            None => Whose::Own,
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
            && journal::prefix_of(&self.db, &self.session, self.whose(), &self.epoch, upto)?
                != self.read
        {
            return Ok(false);
        }
        let start = polled.messages.len();
        loop {
            let page = journal::read_of(
                &self.db,
                &self.session,
                self.whose(),
                self.after,
                journal::MAX_PAGE,
            )?;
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
        crate::discovery::sqlite_stamp(&self.db)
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
        // A sub-agent has no record of its own: its title and state stay
        // as the catalog gave them.
        if self.producer.is_some() {
            return Ok(polled);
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
    use serde_json::Value;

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
                offline_app_fixtures: true,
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

    fn add_subagent_item(db: &Path, agent: &str, id: &str, sequence: i64, text: &str) {
        add_item(db, SESSION, id, 1, sequence, text);
        rusqlite::Connection::open(db)
            .unwrap()
            .execute(
                "UPDATE journal_items SET root = 0, producer_agent_id = ?1,
                    payload_json = json_set(payload_json, '$.agentId', ?1)
                 WHERE item_id = ?2",
                params![agent, id],
            )
            .unwrap();
    }

    #[test]
    fn a_subagent_is_a_hidden_child_with_its_own_history() {
        let dir = tempfile::tempdir().unwrap();
        let db = new_store(dir.path());
        add_record(&db, SESSION, &chat());
        add_item(&db, SESSION, "item-1", 1, 1, "one");
        add_subagent_item(&db, "agent-1", "sub-1", 2, "looking");
        // A sub-agent whose id could not be told from the id's own parts,
        // and one of a session that is not listed.
        add_subagent_item(&db, "agent:2", "sub-x", 3, "x");
        let draft = "44444444-4444-4444-8444-444444444444";
        let mut never_ran = record(draft, lease("released", false, false, 1), Value::Null);
        never_ran.as_object_mut().unwrap().remove("lastTurn");
        add_record(&db, draft, &never_ran);
        add_item(&db, draft, "draft-1", 1, 1, "y");
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute(
                "UPDATE journal_items SET root = 0, producer_agent_id = 'agent-3'
                 WHERE item_id = 'draft-1'",
                [],
            )
            .unwrap();

        let rows = scan(&db).unwrap();
        assert_eq!(rows.len(), 2);
        let (parent, child) = (&rows[0], &rows[1]);
        assert_eq!(child.id, format!("orca-subagent:{SESSION}:agent-1"));
        assert_eq!(
            crate::session_ref::Domain::of(&child.id),
            crate::session_ref::Domain::App
        );
        assert!(child.hidden && !parent.hidden);
        assert_eq!(child.parent_id.as_deref(), Some(SESSION));
        assert_eq!(child.relation, "subagent");
        assert_eq!(child.provider, parent.provider);
        assert_eq!(child.meta.cwd, parent.meta.cwd);
        assert_eq!(child.meta.state, SessionState::Unknown);
        assert!(!child.muster_archivable);

        // Each reads its own rows, and a new row of one is not the other's.
        let mut own = OrcaViewer::open(parent);
        let mut sub = OrcaViewer::open(child);
        let texts = |polled: &Polled| -> Vec<String> {
            polled.messages.iter().map(|m| m.text.clone()).collect()
        };
        assert_eq!(texts(&own.poll().unwrap()), ["one"]);
        assert_eq!(texts(&sub.poll().unwrap()), ["looking"]);
        add_subagent_item(&db, "agent-1", "sub-2", 4, "found it");
        let next = sub.poll().unwrap();
        assert!(!next.reset && !next.meta_changed && next.state.is_none());
        assert_eq!(texts(&next), ["found it"]);
        let quiet = own.poll().unwrap();
        assert!(!quiet.reset && quiet.messages.is_empty());

        // A sub-agent's revised row resets its history only.
        add_subagent_item(&db, "agent-1", "sub-1", 2, "looking again");
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute(
                "UPDATE journal_items SET revision = 2 WHERE item_id = 'sub-1'",
                [],
            )
            .unwrap();
        let revised = sub.poll().unwrap();
        assert!(revised.reset);
        assert_eq!(texts(&revised), ["looking again", "found it"]);
        assert!(!own.poll().unwrap().reset);
    }

    #[tokio::test]
    async fn muster_archives_a_chat_in_its_own_catalog_until_orca_records_it_anew() {
        use muster_proto::v1::{AgentOrganizeRequest, agent_organize_request::Action};
        let dir = tempfile::tempdir().unwrap();
        let db = new_store(dir.path());
        add_record(&db, SESSION, &chat());
        add_item(&db, SESSION, "item-1", 1, 1, "one");
        add_subagent_item(&db, "agent-1", "sub-1", 2, "looking");
        // The owner's switch is off: the archive is Muster's alone.
        let service = crate::AgentService::start(crate::AgentConfig {
            codex_home: None,
            claude_home: None,
            claude_desktop: None,
            deepseek_home: None,
            offline_app_fixtures: true,
            orca: crate::orca_ide::Settings {
                home: Some(dir.path().to_owned()),
                control: Default::default(),
            },
            ..Default::default()
        });
        service.rescan().await;
        let listed = || {
            let rows = service.list(Some(crate::orca_ide::PROVIDER), 0);
            rows.iter().any(|row| row.id == SESSION)
        };
        assert!(listed());
        let shown = service.session(SESSION).unwrap();
        assert!(shown.muster_archivable && !shown.archived);
        assert_eq!(shown.subagents.len(), 1);
        let child = &shown.subagents[0];
        assert!(child.read_only && !child.muster_archivable);

        let archive = |session: &str| AgentOrganizeRequest {
            session: session.into(),
            action: Action::Archive as i32,
            ..Default::default()
        };
        assert!(!service.archives_in_muster(&archive(&child.id)));
        assert!(service.archives_in_muster(&archive(SESSION)));
        let stamp = || store::session(&db, SESSION).unwrap().unwrap().updated_ms;
        let before = stamp();
        assert_eq!(service.organize(archive(SESSION)).await.unwrap(), SESSION);
        assert!(!listed());
        assert_eq!(stamp(), before);

        // Orca records the chat anew: it is listed again.
        let later = SystemTime::now() + Duration::from_secs(120);
        let later = later.duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute(
                "UPDATE agent_session_records
                 SET record_json = json_set(record_json, '$.updatedAt', ?1)
                 WHERE session_id = ?2",
                params![later, SESSION],
            )
            .unwrap();
        service.rescan().await;
        assert!(listed());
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
