//! Last conversation-message time, independent of transcript filesystem mtime.
use crate::model::Provider;
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// When a message a person reads was written: the grammar's message rule
/// with a user or assistant role and content (text or media).
fn timestamp(record: &Value, provider: Provider) -> Option<u64> {
    use crate::profile::field;
    let (records, _) = provider.jsonl()?;
    let message = crate::jsonl::message(records, record)?;
    if !matches!(
        field(message, records.message.role).as_str(),
        Some("user" | "assistant")
    ) {
        return None;
    }
    let rule = &records.message;
    let types: Vec<&str> = rule
        .text_blocks
        .iter()
        .chain(rule.media_blocks)
        .copied()
        .collect();
    if !crate::jsonl::has_content(field(message, rule.content), &types) {
        return None;
    }
    let time = crate::jsonl::timestamp(records, record);
    (time > 0).then_some(time)
}

/// Scan backwards, keeping only one bounded JSON line in memory. Ignore a
/// partial final line: it will be reconsidered after the next file change.
#[cfg(test)]
pub fn last_message_time(path: &Path, provider: Provider) -> std::io::Result<u64> {
    last_message_time_scoped(path, provider, false)
}

pub(crate) fn last_message_time_scoped(
    path: &Path,
    provider: Provider,
    child: bool,
) -> std::io::Result<u64> {
    let hooks = provider.jsonl().map(|(_, hooks)| hooks);
    Ok(last_record(path, |r| {
        let own = hooks
            .filter(|_| child)
            .and_then(|hooks| hooks.child_record(r));
        timestamp(own.as_ref().unwrap_or(r), provider)
    })?
    .unwrap_or(0))
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) struct FileStamp {
    modified: std::time::SystemTime,
    length: u64,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}
impl FileStamp {
    pub(crate) fn read(path: &Path) -> Option<Self> {
        let m = std::fs::metadata(path).ok()?;
        Some(Self {
            modified: m.modified().ok()?,
            length: m.len(),
            #[cfg(unix)]
            identity: {
                use std::os::unix::fs::MetadataExt;
                (m.dev(), m.ino(), m.ctime(), m.ctime_nsec())
            },
        })
    }
}
/// The live catalog keeps one segment per session. Retain the other
/// segments' scalar results too, without caching any transcript text.
#[derive(Default)]
pub(crate) struct TailCache(std::collections::HashMap<std::path::PathBuf, Tail>);

struct Tail {
    provider: Provider,
    child: bool,
    stamp: FileStamp,
    time: u64,
    state: Option<crate::model::SessionState>,
}

impl TailCache {
    pub(crate) fn retain(&mut self, paths: &std::collections::HashSet<std::path::PathBuf>) {
        self.0.retain(|p, _| paths.contains(p));
    }

    pub(crate) fn refresh(&mut self, d: &mut crate::viewer::Discovered) {
        let child = d.parent_id.is_some();
        let turn = child_transcript(d);
        let before = FileStamp::read(&d.path);
        if let Some(tail) = self.0.get(&d.path)
            && Some(tail.stamp) == before
            && tail.provider == d.provider
            && tail.child == child
            && tail.state.is_some() == turn
        {
            d.meta.updated_unix = tail.time;
            if let Some(state) = tail.state {
                d.meta.state = state;
            }
            return;
        }
        self.0.remove(&d.path);
        let time = last_message_time_scoped(&d.path, d.provider, child);
        let activity = turn.then(|| activity_at_scope(&d.path, d.provider, 0, true));
        d.meta.updated_unix = time.as_ref().copied().unwrap_or_default();
        if let Some(result) = &activity {
            d.meta.state = result
                .as_ref()
                .map_or(crate::model::SessionState::Unknown, |x| x.0);
        }
        if let Some(stamp) = before
            && FileStamp::read(&d.path) == Some(stamp)
            && let Ok(time) = time
            && let Ok(state) = activity.transpose()
        {
            self.0.insert(
                d.path.clone(),
                Tail {
                    provider: d.provider,
                    child,
                    stamp,
                    time,
                    state: state.map(|x| x.0),
                },
            );
        }
    }
}

type Activity = (crate::model::SessionState, u64);
struct CachedActivity {
    path: std::path::PathBuf,
    provider: Provider,
    start: u64,
    child: bool,
    stamp: FileStamp,
    value: Activity,
}
#[derive(Default)]
pub(crate) struct ActivityReader {
    entries: std::collections::HashMap<String, CachedActivity>,
}
impl ActivityReader {
    pub(crate) fn read(
        &mut self,
        id: &str,
        path: &Path,
        provider: Provider,
        start: u64,
        child: bool,
    ) -> Activity {
        let stamp = FileStamp::read(path);
        if let Some(entry) = self.entries.get(id)
            && Some(entry.stamp) == stamp
            && entry.path == path
            && entry.provider == provider
            && entry.start == start
            && entry.child == child
        {
            return entry.value;
        }
        self.entries.remove(id);
        let Ok(value) = activity_at_scope(path, provider, start, child) else {
            return (crate::model::SessionState::Unknown, 0);
        };
        if let Some(stamp) = stamp
            && FileStamp::read(path) == Some(stamp)
        {
            self.entries.insert(
                id.to_owned(),
                CachedActivity {
                    path: path.to_owned(),
                    provider,
                    start,
                    child,
                    stamp,
                    value,
                },
            );
        }
        value
    }
    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&str) -> bool) {
        self.entries.retain(|id, _| keep(id));
    }
}

/// A subagent's transcript, whose own turn the scan reads into its
/// `meta.state`: a hidden child of a provider that keeps
/// one JSONL file per session. A shared store (Codex's history database,
/// Orca's journal) or an app's snapshot is not one.
pub(crate) fn child_transcript(d: &crate::viewer::Discovered) -> bool {
    d.hidden
        && d.provider.file_transcripts()
        && !crate::app_rpc::is(d)
        && !crate::codex_history::is(d)
}

/// The newest dated lifecycle or conversation record for this worker
/// generation. In a child's scope (`sidechain`) a turn the person
/// interrupted is `Ended`.
fn activity_at_scope(
    path: &Path,
    provider: Provider,
    process_start: u64,
    sidechain: bool,
) -> std::io::Result<Activity> {
    use crate::model::SessionState as S;
    let Some((records, hooks)) = provider.jsonl() else {
        return Ok((S::Unknown, 0));
    };
    Ok(last_record(path, |r| {
        let normalized;
        let r = if sidechain && r["isSidechain"] == true {
            normalized = {
                let mut record = r.clone();
                record["isSidechain"] = Value::Bool(false);
                record
            };
            &normalized
        } else {
            r
        };
        if sidechain && hooks.child_interrupted(r) && !crate::jsonl::skipped(records, r) {
            let ts = crate::jsonl::timestamp(records, r);
            if ts > 0 {
                return Some((S::Ended, ts));
            }
        }
        let (state, ts) = record_state(records, r)?;
        // A start left behind by a previous worker launch is not current work.
        Some((
            if state == S::Running && ts < process_start / 1_000_000 {
                S::Unknown
            } else {
                state
            },
            ts,
        ))
    })?
    .unwrap_or((S::Unknown, 0)))
}

/// A dated record's turn state under the provider's grammar: a turn's end
/// is idle, its start or a non-final message is running; `None` for every
/// other record.
fn record_state(
    records: &crate::profile::Records,
    r: &Value,
) -> Option<(crate::model::SessionState, u64)> {
    use crate::model::SessionState as S;
    use crate::profile::field;
    let ts = crate::jsonl::timestamp(records, r);
    if ts == 0 || crate::jsonl::skipped(records, r) {
        return None;
    }
    let turn = &records.turn;
    let state = if turn.ends(r) {
        S::Idle
    } else if turn.started.as_ref().is_some_and(|m| m.matches(r)) {
        S::Running
    } else if records.message.when.matches(r) {
        let envelope = records.message.envelope(r);
        let final_phase = turn.final_phase.is_some_and(|phase| {
            records
                .message
                .phase
                .is_some_and(|p| field(envelope, p) == phase)
        });
        if final_phase {
            S::Idle
        } else if turn.activity_on_messages {
            S::Running
        } else {
            return None;
        }
    } else {
        return None;
    };
    Some((state, ts))
}

/// The record that ended the newest turn of a JSONL transcript, when no
/// turn started after it, by its `uuid` (or its time when it has none).
/// Only the last `window` bytes are read.
pub(crate) fn completed_turn(path: &Path, provider: Provider, window: u64) -> Option<String> {
    let (records, _) = provider.jsonl()?;
    last_record_within(path, window, |r| {
        if r["isSidechain"] == true {
            return None;
        }
        let (state, ts) = record_state(records, r)?;
        Some((state == crate::model::SessionState::Idle).then(|| {
            r["uuid"]
                .as_str()
                .filter(|id| !id.is_empty())
                .map_or_else(|| format!("t{ts}"), str::to_owned)
        }))
    })
    .ok()
    .flatten()
    .flatten()
}

fn last_record<T>(path: &Path, select: impl Fn(&Value) -> Option<T>) -> std::io::Result<Option<T>> {
    last_record_within(path, u64::MAX, select)
}

/// [`last_record`] over at most the last `window` bytes; a line that starts
/// before the window is not read.
pub(crate) fn last_record_within<T>(
    path: &Path,
    window: u64,
    select: impl Fn(&Value) -> Option<T>,
) -> std::io::Result<Option<T>> {
    last_line_within(path, window, |line| {
        serde_json::from_slice::<Value>(line)
            .ok()
            .and_then(|r| select(&r))
    })
}

/// Read complete lines newest first. Borrow normal lines from the input block
/// and assemble only lines that cross block boundaries, in original byte order.
pub(crate) fn last_line_within<T>(
    path: &Path,
    window: u64,
    mut select: impl FnMut(&[u8]) -> Option<T>,
) -> std::io::Result<Option<T>> {
    const MAX_LINE: usize = 4 * 1024 * 1024;
    let mut file = std::fs::File::open(path)?;
    let len = file.metadata()?.len();
    let floor = len.saturating_sub(window);
    let mut offset = len;
    let mut chunk = [0u8; 65536];
    let mut fragments: Vec<Vec<u8>> = Vec::new();
    let mut size = 0usize;
    let mut complete = false;
    while offset > floor {
        let n = (offset - floor).min(chunk.len() as u64) as usize;
        offset -= n as u64;
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(&mut chunk[..n])?;
        let mut end = n;
        // A leading fragment is complete only at the actual start of the file.
        for start in memchr::memrchr_iter(b'\n', &chunk[..n])
            .map(|i| i + 1)
            .chain([0])
        {
            let part = &chunk[start..end];
            if complete {
                size = size.saturating_add(part.len());
                if size <= MAX_LINE {
                    if start == 0 && offset > 0 {
                        if !part.is_empty() {
                            fragments.push(part.to_vec());
                        }
                        break;
                    }
                    let value = if fragments.is_empty() {
                        select(part)
                    } else {
                        let mut line = Vec::with_capacity(size);
                        line.extend_from_slice(part);
                        for fragment in fragments.iter().rev() {
                            line.extend_from_slice(fragment);
                        }
                        select(&line)
                    };
                    if value.is_some() {
                        return Ok(value);
                    }
                }
            }
            if start == 0 {
                break;
            }
            complete = true;
            fragments.clear();
            size = 0;
            end = start - 1;
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::parse_ts;
    #[test]
    fn reverse_scan_preserves_boundaries_and_skips_large_and_partial_lines() {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let exact = vec![b'z'; 4 * 1024 * 1024];
        let mut text = b"first\n".to_vec();
        text.extend_from_slice(&exact);
        text.push(b'\n');
        text.extend_from_slice(&exact);
        text.extend_from_slice(b"!\nlast\npartial");
        file.write_all(&text).unwrap();
        let mut lines = Vec::new();
        last_line_within(file.path(), u64::MAX, |line| {
            lines.push(line.to_vec());
            None::<()>
        })
        .unwrap();
        assert_eq!(lines, [b"last".to_vec(), exact, b"first".to_vec()]);
        assert_eq!(
            last_line_within(file.path(), 12, |s| Some(s.len())).unwrap(),
            None
        );
        assert_eq!(
            last_line_within(file.path(), 13, |s| Some(s.len())).unwrap(),
            Some(4)
        );
    }

    #[test]
    fn child_transcript_time_uses_its_own_sidechain_messages() {
        use std::io::Write;
        let mut file = tempfile::NamedTempFile::new().unwrap();
        writeln!(file, "{}", serde_json::json!({"type":"assistant","isSidechain":true,"timestamp":"2026-11-01T01:00:00Z","message":{"role":"assistant","content":"Child reply"}})).unwrap();
        assert_eq!(
            last_message_time(file.path(), crate::claude::PROVIDER).unwrap(),
            0
        );
        assert_eq!(
            last_message_time_scoped(file.path(), crate::claude::PROVIDER, true).unwrap(),
            parse_ts("2026-11-01T01:00:00Z")
        );
    }

    #[test]
    fn cached_tail_is_scoped_to_the_segment_and_child_role() {
        use crate::claude;
        let root = tempfile::tempdir().unwrap();
        let project = root.path().join("projects/example");
        std::fs::create_dir_all(&project).unwrap();
        let path = project.join("11111111-1111-4111-8111-111111111111.jsonl");
        let record = serde_json::json!({"type":"assistant","isSidechain":true,"timestamp":"2026-11-01T01:00:00Z","message":{"role":"assistant","content":"Child reply"}});
        std::fs::write(&path, format!("{record}\n")).unwrap();
        let mut d = claude::scan(root.path(), &mut claude::Heads::default())
            .pop()
            .unwrap();
        let mut tails = TailCache::default();
        d.parent_id = None;
        d.hidden = false;
        tails.refresh(&mut d);
        assert_eq!(d.meta.updated_unix, 0);
        d.parent_id = Some("parent".into());
        d.hidden = true;
        tails.refresh(&mut d);
        let ts = parse_ts("2026-11-01T01:00:00Z");
        assert_eq!(d.meta.updated_unix, ts);
        d.meta.updated_unix = 0;
        tails.refresh(&mut d);
        assert_eq!(d.meta.updated_unix, ts);
        std::fs::write(&path, "").unwrap();
        tails.refresh(&mut d);
        assert_eq!(d.meta.updated_unix, 0);
        assert_eq!(d.meta.state, crate::model::SessionState::Unknown);
        tails.retain(&Default::default());
        assert!(tails.0.is_empty());
    }

    #[test]
    fn claude_ignores_metadata_tools_sidechains_and_incomplete_records() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        use std::io::Write;
        writeln!(file, "{}", serde_json::json!({"type":"assistant","timestamp":"2026-09-28T01:00:00Z","message":{"role":"assistant","content":[{"type":"text","text":"reply"}]}})).unwrap();
        for extra in [
            serde_json::json!({"type":"progress","timestamp":"2026-09-28T02:00:00Z","data":"x".repeat(70000)}),
            serde_json::json!({"type":"user","timestamp":"2026-09-28T03:00:00Z","message":{"role":"user","content":[{"type":"tool_result","content":"done"}]}}),
            serde_json::json!({"type":"assistant","isSidechain":true,"timestamp":"2026-09-28T04:00:00Z","message":{"role":"assistant","content":"other"}}),
        ] {
            writeln!(file, "{extra}").unwrap();
        }
        write!(file, "{{\"type\":\"assistant\"").unwrap();
        assert_eq!(
            last_message_time(file.path(), crate::claude::PROVIDER).unwrap(),
            parse_ts("2026-09-28T01:00:00Z")
        );
    }
}
