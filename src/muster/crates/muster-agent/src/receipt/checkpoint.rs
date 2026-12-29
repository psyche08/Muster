//! Read-only evidence for an existing ledger operation. Never select a
//! transcript by a path supplied in a request or in a persisted checkpoint.
use super::{text_matches, user_text};
use crate::{codex_history, viewer::Discovered};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Serialize, Deserialize, PartialEq)]
struct FileId(u64, u64);

#[cfg(unix)]
fn identity(meta: &std::fs::Metadata) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    meta.is_file().then(|| FileId(meta.dev(), meta.ino()))
}
#[cfg(not(unix))]
fn identity(_: &std::fs::Metadata) -> Option<FileId> {
    None
}

#[derive(Serialize, Deserialize)]
struct FileMark {
    file: FileId,
    offset: u64,
    boundary: Vec<u8>,
}

impl FileMark {
    fn at(file: &mut std::fs::File, offset: u64) -> Option<Self> {
        let meta = file.metadata().ok()?;
        if meta.len() < offset {
            return None;
        }
        let start = offset.saturating_sub(4096);
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut bytes = vec![0; (offset - start) as usize];
        file.read_exact(&mut bytes).ok()?;
        if !bytes.is_empty() && !bytes.ends_with(b"\n") {
            return None;
        }
        Some(Self {
            file: identity(&meta)?,
            offset,
            boundary: ring::digest::digest(&ring::digest::SHA256, &bytes)
                .as_ref()
                .to_vec(),
        })
    }

    fn matches(&self, path: &Path, d: &Discovered, text: &str) -> Option<bool> {
        let mut f = std::fs::File::open(path).ok()?;
        let now = Self::at(&mut f, self.offset)?;
        if now.file != self.file || now.boundary != self.boundary {
            return None;
        }
        let mut reader = std::io::BufReader::new(f.take(8 * 1024 * 1024));
        let mut line = Vec::new();
        while reader.read_until(b'\n', &mut line).ok()? > 0 {
            if !line.ends_with(b"\n") {
                return None;
            }
            let value = serde_json::from_slice(&line).ok()?;
            if let Some(observed) = user_text(&value, d.provider) {
                return Some(text_matches(d.provider, text, &observed));
            }
            line.clear();
        }
        None
    }
}

#[derive(Serialize, Deserialize)]
struct Projection {
    file: FileId,
    last: Option<(i64, String)>,
    since: i64,
}
fn open(path: &Path) -> Option<Connection> {
    let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
    db.busy_timeout(Duration::from_millis(75)).ok()?;
    Some(db)
}
impl Projection {
    fn capture(path: &Path, id: &str) -> Option<Self> {
        let file = identity(&path.metadata().ok()?)?;
        let db = open(path)?;
        let last=db.query_row("SELECT rollout_ordinal,item_id FROM thread_items WHERE thread_id=?1 ORDER BY rollout_ordinal DESC,item_id DESC LIMIT 1",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional().ok()?;
        let since = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis() as i64;
        Some(Self { file, last, since })
    }
    fn matches(&self, path: &Path, id: &str, text: &str) -> Option<bool> {
        if identity(&path.metadata().ok()?)? != self.file {
            return None;
        }
        let db = open(path)?;
        let tx = db.unchecked_transaction().ok()?;
        if let Some((ordinal, item)) = &self.last {
            tx.query_row("SELECT 1 FROM thread_items WHERE thread_id=?1 AND rollout_ordinal=?2 AND item_id=?3",(id,ordinal,item), |_|Ok(())).ok()?;
        }
        let floor = self.last.as_ref().map_or(-1, |x| x.0);
        // The first new prompt only. A later identical send, prior user
        // turn edited in place or a reprojected old turn cannot substitute.
        let (created,raw):(i64,String)=tx.query_row("SELECT created_at_ms,CASE WHEN length(item_json)<=1048576 THEN item_json END FROM thread_items WHERE thread_id=?1 AND rollout_ordinal>?2 AND item_type='userMessage' ORDER BY rollout_ordinal,item_id LIMIT 1",(id,floor),|r| Ok((r.get(0)?,r.get(1)?))).ok()?;
        if created < self.since {
            return None;
        }
        let value: serde_json::Value = serde_json::from_str(&raw).ok()?;
        if value["type"] != "userMessage" {
            return None;
        }
        let [part] = value["content"].as_array()?.as_slice() else {
            return None;
        };
        if part["type"] != "text" {
            return None;
        }
        Some(text_matches(
            crate::codex::PROVIDER,
            text,
            part["text"].as_str()?,
        ))
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Mark {
    provider: String,
    transcript: Option<FileMark>,
    projection: Option<Projection>,
}

fn projection_path(d: &Discovered) -> Option<PathBuf> {
    if codex_history::is(d) {
        return Some(d.path.clone());
    }
    if d.provider != crate::codex::PROVIDER {
        return None;
    }
    let root = d
        .path
        .ancestors()
        .find(|p| p.file_name().is_some_and(|s| s == "sessions"))?
        .parent()?;
    let mut registered = d.clone();
    registered.path = root.join("thread_history_1.sqlite");
    (codex_history::receipt_rollout(&registered)? == d.path).then_some(registered.path)
}
fn transcript(d: &Discovered) -> Option<PathBuf> {
    if codex_history::is(d) {
        codex_history::receipt_rollout(d)
    } else {
        Some(d.path.clone())
    }
}

pub(super) struct Live {
    mark: Mark,
    db: Option<PathBuf>,
    id: String,
    pub(super) text: String,
    next: std::time::Instant,
}
impl Live {
    pub(super) fn capture(
        d: &Discovered,
        text: &str,
        tail: Option<&crate::transcript::Tail>,
    ) -> Option<Self> {
        if !matches!(d.provider.as_str(), "codex" | "claude") {
            return None;
        }
        let transcript = tail.and_then(|t| {
            if crate::transcript::compressed(t.path()) {
                return None;
            }
            FileMark::at(&mut std::fs::File::open(t.path()).ok()?, t.offset())
        });
        let db = projection_path(d);
        let projection = db.as_ref().and_then(|p| Projection::capture(p, &d.id));
        if transcript.is_none() && projection.is_none() {
            return None;
        }
        Some(Self {
            mark: Mark {
                provider: d.provider.as_str().into(),
                transcript,
                projection,
            },
            db,
            id: d.id.clone(),
            text: text.into(),
            next: std::time::Instant::now() + Duration::from_millis(400),
        })
    }
    pub(super) fn confirmed(&mut self) -> bool {
        if std::time::Instant::now() < self.next {
            return false;
        }
        self.next = std::time::Instant::now() + Duration::from_millis(500);
        self.mark
            .projection
            .as_ref()
            .zip(self.db.as_ref())
            .is_some_and(|(p, path)| p.matches(path, &self.id, &self.text) == Some(true))
    }
    pub(super) fn encode(&self) -> Result<Vec<u8>, crate::Error> {
        serde_json::to_vec(&self.mark).map_err(|e| crate::Error::Io(e.to_string()))
    }
}
pub(crate) fn verify(data: &[u8], d: &Discovered, text: &str) -> bool {
    let Ok(mark) = serde_json::from_slice::<Mark>(data) else {
        return false;
    };
    if d.provider.as_str() != mark.provider || text.trim().is_empty() {
        return false;
    }
    if let Some(file) = mark.transcript
        && let Some(path) = transcript(d)
        && let Some(found) = file.matches(&path, d, text)
    {
        return found;
    }
    mark.projection
        .zip(projection_path(d))
        .is_some_and(|(p, path)| p.matches(&path, &d.id, text) == Some(true))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::io::Write;
    fn session(path: &Path) -> Discovered {
        Discovered {
            id: "qa-test".into(),
            provider: crate::codex::PROVIDER,
            path: path.to_owned(),
            modified: UNIX_EPOCH,
            size: 0,
            archived: false,
            hidden: false,
            parent_id: None,
            relation: "",
            meta: Default::default(),
            custom_title: false,
            entrypoint: None,
            launch: "",
            muster_archivable: false,
        }
    }
    fn append(db: &Connection, ordinal: i64, thread: &str, msg: &str, ms: i64) {
        let raw = serde_json::json!({"type":"userMessage","content":[{"type":"text","text":msg}]})
            .to_string();
        db.execute(
            "INSERT INTO thread_items VALUES(?1,?2,?3,'userMessage',?4,?5)",
            (thread, ordinal, format!("id-{ordinal}"), raw, ms),
        )
        .unwrap();
    }
    #[test]
    fn paginated_no_rollout_requires_a_fresh_matching_user_turn() {
        let temp = tempfile::tempdir().unwrap();
        let d = session(&temp.path().join("thread_history_1.sqlite"));
        let db = Connection::open(&d.path).unwrap();
        db.execute_batch("CREATE TABLE thread_items(thread_id TEXT,rollout_ordinal INTEGER,item_id TEXT,item_type TEXT,item_json TEXT,created_at_ms INTEGER)").unwrap();
        append(&db, 1, &d.id, "new QA turn", 1);
        let mut receipt = super::super::Receipt::for_session(&d, "new QA turn").unwrap();
        let live = receipt.1.as_mut().unwrap();
        let bytes = live.encode().unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("new QA turn"));
        let now = live.mark.projection.as_ref().unwrap().since;
        append(&db, 2, "other", "new QA turn", now);
        assert!(!verify(&bytes, &d, "new QA turn"));
        append(&db, 2, &d.id, "new QA turn", now - 10000);
        assert!(!verify(&bytes, &d, "new QA turn"));
        db.execute("DELETE FROM thread_items WHERE rollout_ordinal=2", [])
            .unwrap();
        append(&db, 3, &d.id, "new QA turn", now + 1);
        assert!(!verify(&bytes, &d, "different"));
        assert!(verify(&bytes, &d, "new QA turn"));
        live.next = std::time::Instant::now();
        assert!(receipt.confirmed());
        db.execute("DELETE FROM thread_items WHERE rollout_ordinal=1", [])
            .unwrap();
        assert!(!verify(&bytes, &d, "new QA turn"));
    }
    #[test]
    fn restart_checks_file_boundary_and_first_prompt_only() {
        let mut f = tempfile::NamedTempFile::new().unwrap();
        let d = session(f.path());
        let line = |msg: &str| {
            serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":msg}]}}).to_string()
        };
        writeln!(f, "{}", line("QA")).unwrap();
        let receipt = super::super::Receipt::for_session(&d, "QA").unwrap();
        let mark = receipt.1.unwrap().encode().unwrap();
        assert!(!verify(&mark, &d, "QA"));
        write!(f, "{}", line("QA")).unwrap();
        assert!(!verify(&mark, &d, "QA"));
        writeln!(f).unwrap();
        assert!(verify(&mark, &d, "QA"));
        writeln!(f, "{}", line("later")).unwrap();
        assert!(!verify(&mark, &d, "later"));
        f.seek(SeekFrom::Start(0)).unwrap();
        write!(f, "x").unwrap();
        assert!(!verify(&mark, &d, "QA"));
    }
}
