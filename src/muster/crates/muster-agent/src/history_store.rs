//! Disposable, source-bound projections. Never used for control or authorization.
use crate::model::Message;
use muster_proto::{Message as _, outline, v1};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// Include identity and change time: a same-sized replacement or an in-place
/// rewrite must not inherit the previous projection. Only plain JSONL sources
/// use this store; multi-file databases and compressed readers retain their own
/// authoritative read path.
pub(crate) fn stamp(source: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::metadata(source).ok()?;
        Some(format!(
            "{}:{}:{}:{}:{}:{}:{}",
            metadata.dev(),
            metadata.ino(),
            metadata.len(),
            metadata.mtime(),
            metadata.mtime_nsec(),
            metadata.ctime(),
            metadata.ctime_nsec()
        ))
    }
    #[cfg(windows)]
    {
        use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle};
        use windows_sys::Win32::Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_BASIC_INFO, FileBasicInfo, GetFileInformationByHandle,
            GetFileInformationByHandleEx,
        };
        // Asking for no access, as `metadata` does, is never refused because
        // a writer has the file open.
        let file = std::fs::OpenOptions::new()
            .access_mode(0)
            .open(source)
            .ok()?;
        let mut id = BY_HANDLE_FILE_INFORMATION::default();
        let mut times = FILE_BASIC_INFO::default();
        // SAFETY: the handle is live, and each buffer is a live structure of
        // the type and size the call writes.
        let known = unsafe {
            GetFileInformationByHandle(file.as_raw_handle(), &mut id) != 0
                && GetFileInformationByHandleEx(
                    file.as_raw_handle(),
                    FileBasicInfo,
                    (&raw mut times).cast(),
                    size_of::<FILE_BASIC_INFO>() as u32,
                ) != 0
        };
        known.then(|| {
            let pair = |high: u32, low: u32| (u64::from(high) << 32) | u64::from(low);
            format!(
                "{}:{}:{}:{}:{}",
                id.dwVolumeSerialNumber,
                pair(id.nFileIndexHigh, id.nFileIndexLow),
                pair(id.nFileSizeHigh, id.nFileSizeLow),
                times.LastWriteTime,
                times.ChangeTime
            )
        })
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = source;
        None
    }
}

fn path(root: &Path, session: &str, source: &Path) -> PathBuf {
    // Parser/profile changes in a newly installed binary cannot reuse an old
    // normalized projection even when the provider source has not changed.
    static BINARY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let binary = BINARY.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .and_then(|p| stamp(&p))
            .unwrap_or_default()
    });
    // Projections carry turn costs, so a newly installed price catalog
    // (ADR 0013) prices them again.
    let prices = crate::price_catalog::revision();
    let mut hash = Sha256::new();
    for part in [
        session.as_bytes(),
        source.as_os_str().as_encoded_bytes(),
        binary.as_bytes(),
        prices.as_bytes(),
    ] {
        hash.update((part.len() as u64).to_be_bytes());
        hash.update(part);
    }
    root.join(format!("{}.sqlite", hex::encode(hash.finalize())))
}

fn private_db(root: &Path, session: &str, source: &Path) -> Option<Connection> {
    private_file(&path(root, session, source))
}

pub(crate) fn private_file(file: &Path) -> Option<Connection> {
    let root = file.parent()?;
    let mut directory = std::fs::DirBuilder::new();
    directory.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        directory.mode(0o700);
    }
    directory.create(root).ok()?;
    // Pre-create privately rather than relying on the process umask.
    let mut options = std::fs::OpenOptions::new();
    options.create(true).write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(file).ok()?;
    let db = Connection::open(file).ok()?;
    db.busy_timeout(std::time::Duration::from_secs(1)).ok()?;
    Some(db)
}

// Independent namespace from normalized JSONL history. The caller verifies
// the exact consumed prefix, including bytes of partially recorded turns.
pub(crate) fn read_usage(root: &Path, session: &str, source: &Path) -> Option<Vec<u8>> {
    let db = Connection::open_with_flags(
        path(root, &format!("usage-v1:{session}"), source),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    db.query_row(
        "SELECT body FROM usage WHERE id=1 AND length(body) <= 8388608",
        [],
        |r| r.get(0),
    )
    .ok()
}

pub(crate) fn write_usage(root: &Path, session: &str, source: &Path, body: &[u8]) -> Option<()> {
    if body.len() > 8 << 20 {
        return None;
    }
    let db = private_db(root, &format!("usage-v1:{session}"), source)?;
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS usage (id INTEGER PRIMARY KEY, body BLOB NOT NULL)",
    )
    .ok()?;
    db.execute("INSERT OR REPLACE INTO usage VALUES(1, ?1)", [body])
        .ok()?;
    drop(db);
    prune(root, 128 * 1024 * 1024);
    Some(())
}

pub(crate) fn write(
    root: &Path,
    session: &str,
    source: &Path,
    expected: &str,
    messages: &[Message],
) -> Option<()> {
    if stamp(source).as_deref() != Some(expected) {
        return None;
    }
    let mut db = private_db(root, session, source)?;
    // The outline (ADR 0010) is stored beside the records, with the items
    // that start a turn marked for turn pages.
    db.execute_batch("CREATE TABLE IF NOT EXISTS metadata (version INTEGER, stamp TEXT); CREATE TABLE IF NOT EXISTS messages (position INTEGER PRIMARY KEY, id TEXT, body BLOB); CREATE INDEX IF NOT EXISTS message_ids ON messages(id,position); CREATE TABLE IF NOT EXISTS outline (position INTEGER PRIMARY KEY, id TEXT, body BLOB, turn INTEGER); CREATE INDEX IF NOT EXISTS outline_ids ON outline(id,position); CREATE INDEX IF NOT EXISTS outline_turns ON outline(turn,position);").ok()?;
    let existing: Option<String> = db
        .query_row("SELECT stamp FROM metadata WHERE version=6", [], |row| {
            row.get(0)
        })
        .optional()
        .ok()?;
    if existing.as_deref() == Some(expected) {
        return Some(());
    }
    let tx = db.transaction().ok()?;
    tx.execute_batch("DELETE FROM metadata; DELETE FROM messages; DELETE FROM outline;")
        .ok()?;
    {
        let encoded: Vec<_> = messages
            .iter()
            .map(|message| message.to_proto().encode_to_vec())
            .collect();
        let mut insert = tx.prepare("INSERT INTO messages VALUES (?1,?2,?3)").ok()?;
        for (position, (message, body)) in messages.iter().zip(&encoded).enumerate() {
            insert
                .execute(params![position as i64, message.id, body])
                .ok()?;
        }
        let mut outline = outline::Outline::default();
        outline.update(messages);
        let mut insert = tx
            .prepare("INSERT INTO outline VALUES (?1,?2,?3,?4)")
            .ok()?;
        for (position, item) in outline.items().iter().enumerate() {
            let (id, body) = match item {
                outline::Item::Record(i) => (messages[*i].id.clone(), encoded[*i].clone()),
                outline::Item::Work(work) => {
                    work.hash(|| {
                        muster_proto::history::hash_encoded(encoded[work.range.clone()].iter())
                    });
                    let message = outline::message(messages, item, Message::to_proto);
                    (message.id.clone(), message.encode_to_vec())
                }
            };
            insert
                .execute(params![
                    position as i64,
                    id,
                    body,
                    outline.starts_turn(position)
                ])
                .ok()?;
        }
    }
    if stamp(source).as_deref() != Some(expected) {
        return None;
    }
    tx.execute("INSERT INTO metadata VALUES (6,?1)", [expected])
        .ok()?;
    tx.commit().ok()?;
    drop(db);
    prune(root, 128 * 1024 * 1024);
    Some(())
}

fn prune(root: &Path, budget: u64) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().is_none_or(|e| e != "sqlite") {
                return None;
            }
            let meta = entry.metadata().ok()?;
            Some((meta.modified().ok()?, meta.len(), path))
        })
        .collect();
    files.sort_by_key(|(modified, _, _)| *modified);
    let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
    for (_, size, file) in files {
        if total <= budget {
            break;
        }
        if std::fs::remove_file(file).is_ok() {
            total -= size;
        }
    }
}

pub(crate) fn read(
    root: &Path,
    source: &Path,
    request: &v1::AgentMessagesRequest,
) -> Option<(v1::AgentMessagePage, String)> {
    // Catch-up proofs go to the live reader and its generation-scoped hash
    // index, and so do work pages.
    if !request.after_id.is_empty() || !request.work_id.is_empty() {
        return None;
    }
    let (table, count) = match request.turns {
        0 if request.tail == 0 => ("messages", 50),
        0 => ("messages", request.tail.min(2000) as i64),
        _ if request.tail == 0 => ("outline", outline::PAGE as i64),
        _ => ("outline", request.tail.min(2000) as i64),
    };
    let expected = stamp(source)?;
    let mut db = Connection::open_with_flags(
        path(root, &request.session, source),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()?;
    let tx = db.transaction().ok()?;
    let saved: String = tx
        .query_row("SELECT stamp FROM metadata WHERE version=6", [], |row| {
            row.get(0)
        })
        .ok()?;
    if saved != expected {
        return None;
    }
    let end: i64 = if request.before_id.is_empty() {
        tx.query_row(
            &format!("SELECT COALESCE(MAX(position)+1,0) FROM {table}"),
            [],
            |r| r.get(0),
        )
        .ok()?
    } else {
        tx.query_row(
            &format!("SELECT position FROM {table} WHERE id=?1 ORDER BY position LIMIT 1"),
            [&request.before_id],
            |r| r.get(0),
        )
        .optional()
        .ok()??
    };
    // A turn page starts at the `turns`-th turn before its end, or earlier
    // records when there are fewer turns.
    let earliest: i64 = if request.turns > 0 {
        tx.query_row(
            "SELECT position FROM outline WHERE turn=1 AND position<?1 ORDER BY position DESC LIMIT 1 OFFSET ?2",
            params![end, request.turns as i64 - 1],
            |r| r.get(0),
        )
        .optional()
        .ok()?
        .unwrap_or(0)
    } else {
        0
    };
    let start = (end - count).max(earliest).max(0);
    let mut messages = Vec::new();
    let mut bytes = 0;
    let mut capped = false;
    {
        let mut query = tx
            .prepare(&format!(
                "SELECT body FROM {table} WHERE position>=?1 AND position<?2 ORDER BY position DESC"
            ))
            .ok()?;
        let mut rows = query.query(params![start, end]).ok()?;
        while let Some(row) = rows.next().ok()? {
            let body = row.get_ref(0).ok()?.as_blob().ok()?;
            bytes += body.len() + 5;
            if !messages.is_empty() && bytes > muster_proto::history::PAGE_BYTES {
                capped = true;
                break;
            }
            messages.push(v1::AgentMessage::decode(body).ok()?);
        }
    }
    messages.reverse();
    if (!capped && messages.len() != (end - start) as usize)
        || stamp(source).as_deref() != Some(&expected)
    {
        return None;
    }
    Some((
        v1::AgentMessagePage {
            session: request.session.clone(),
            messages,
            has_more: start > 0 || capped,
            outline: request.turns > 0,
            ..Default::default()
        },
        expected,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pages_are_bounded_and_rewrites_invalidate() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("session.jsonl");
        std::fs::write(&source, "initial").unwrap();
        let messages: Vec<_> = (0..1000)
            .map(|i| Message {
                id: format!("m{i}"),
                role: crate::model::Role::User,
                kind: crate::model::MessageKind::Text,
                text: String::new(),
                ts_unix: 0,
                usage: None,
                phase: String::new(),
                tool_name: String::new(),
                tool_call_id: String::new(),
                questions: Vec::new(),
                preview_jpegs: Vec::new(),
                text_text: None,
                tool_status: String::new(),
            })
            .collect();
        let saved = stamp(&source).unwrap();
        write(&dir.path().join("index"), "s", &source, &saved, &messages).unwrap();
        let mut request = v1::AgentMessagesRequest {
            session: "s".into(),
            tail: 10,
            ..Default::default()
        };
        let (page, _) = read(&dir.path().join("index"), &source, &request).unwrap();
        assert_eq!(page.messages.len(), 10);
        assert_eq!(page.messages[0].id, "m990");
        assert!(page.has_more);
        request.before_id = "m990".into();
        assert_eq!(
            read(&dir.path().join("index"), &source, &request)
                .unwrap()
                .0
                .messages[0]
                .id,
            "m980"
        );
        request.before_id = "missing".into();
        assert!(read(&dir.path().join("index"), &source, &request).is_none());
        request.before_id.clear();
        // Windows stamps files with a clock that moves in ticks of up to 15.6 ms.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&source, "changed").unwrap(); // same length, same inode
        assert!(read(&dir.path().join("index"), &source, &request).is_none());
        assert!(write(&dir.path().join("index"), "s", &source, &saved, &messages).is_none());
    }

    #[test]
    fn a_replacement_or_an_append_by_an_open_writer_changes_the_stamp() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("session.jsonl");
        let mut writer = std::fs::File::create(&source).unwrap();
        writer.write_all(b"initial").unwrap();
        let first = stamp(&source).unwrap();
        assert_eq!(stamp(&source).as_ref(), Some(&first));
        writer.write_all(b" more").unwrap();
        let appended = stamp(&source).unwrap();
        assert_ne!(appended, first);
        drop(writer);
        let other = dir.path().join("other.jsonl");
        std::fs::write(&other, "changed size").unwrap();
        let time = std::fs::metadata(&source).unwrap().modified().unwrap();
        std::fs::File::options()
            .write(true)
            .open(&other)
            .and_then(|file| file.set_modified(time))
            .unwrap();
        std::fs::rename(&other, &source).unwrap();
        assert_eq!(std::fs::metadata(&source).unwrap().len(), 12);
        assert_ne!(stamp(&source).unwrap(), appended);
        assert!(stamp(&other).is_none());
    }

    #[test]
    fn stored_outlines_match_the_live_outline() {
        use crate::model::{MessageKind, Role};
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("session.jsonl");
        std::fs::write(&source, "initial").unwrap();
        let record = |id: String, role, kind, text: &str| Message {
            id,
            role,
            kind,
            text: text.into(),
            ts_unix: 0,
            usage: None,
            phase: String::new(),
            tool_name: String::new(),
            tool_call_id: String::new(),
            questions: Vec::new(),
            preview_jpegs: Vec::new(),
            text_text: None,
            tool_status: String::new(),
        };
        let mut messages = Vec::new();
        for turn in 0..25 {
            messages.push(record(
                format!("p{turn}"),
                Role::User,
                MessageKind::Text,
                "go",
            ));
            for step in 0..30 {
                messages.push(record(
                    format!("t{turn}-{step}"),
                    Role::Assistant,
                    MessageKind::ToolCall,
                    "{}",
                ));
            }
            messages.push(record(
                format!("a{turn}"),
                Role::Assistant,
                MessageKind::Text,
                "done",
            ));
        }
        let saved = stamp(&source).unwrap();
        let root = dir.path().join("index");
        write(&root, "s", &source, &saved, &messages).unwrap();
        let mut live = outline::Outline::default();
        for (before_id, tail) in [("", 0), ("", 12), ("p15", 0), ("p3", 0)] {
            let request = v1::AgentMessagesRequest {
                session: "s".into(),
                turns: 10,
                tail,
                before_id: before_id.into(),
                ..Default::default()
            };
            let (stored, _) = read(&root, &source, &request).unwrap();
            assert!(stored.outline);
            let live = live.page(&messages, &request, Message::to_proto);
            assert_eq!(stored.messages, live.messages, "{before_id} {tail}");
            assert_eq!(stored.has_more, live.has_more, "{before_id} {tail}");
        }
        let (latest, _) = read(
            &root,
            &source,
            &v1::AgentMessagesRequest {
                session: "s".into(),
                turns: 10,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(latest.messages[0].id, "p15");
        assert_eq!(latest.messages.len(), 9 * 3 + 32);
        let work = latest.messages[1].clone();
        assert!(
            read(
                &root,
                &source,
                &v1::AgentMessagesRequest {
                    session: "s".into(),
                    work_id: work.id,
                    work_hash: work.work.unwrap().hash,
                    ..Default::default()
                },
            )
            .is_none(),
            "work pages are served live"
        );
    }
}
