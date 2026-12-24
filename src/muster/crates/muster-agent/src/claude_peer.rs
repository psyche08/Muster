//! Claude Desktop Code peer messages are provider metadata. Project only
//! verified local Muster envelopes in their original desktop transcript.
//! Rendering history never grants input authority (ADR 0005).
use serde_json::Value;

fn address(mid: &str) -> String {
    format!("uds:/tmp/cc-socks/muster-{mid}.sock")
}

pub(crate) fn local_id(d: &crate::viewer::Discovered) -> Option<&str> {
    (d.provider == crate::claude::PROVIDER
        && d.entrypoint.as_deref() == Some("claude-desktop")
        && d.launch == "desktop"
        && d.parent_id.is_none()
        && !d.hidden
        && crate::viewer::is_uuid(&d.id))
    .then_some(d.id.as_str())
}

pub(crate) fn prompt<'a>(r: &'a Value, session: &str, expected: Option<&str>) -> Option<&'a str> {
    if r["isMeta"] != true
        || r["isSidechain"] != false
        || r["type"] != "user"
        || r["message"]["role"] != "user"
        || r["turnOrigin"] != "peer"
        || r["entrypoint"] != "claude-desktop"
        || r["sessionId"] != session
    {
        return None;
    }
    let o = &r["origin"];
    let mid = o["msg_id"].as_str()?;
    let pid = u32::try_from(o["verifiedPeerPid"].as_u64()?).ok()?;
    if pid <= 1
        || o["kind"] != "peer"
        || o["name"] != "Muster"
        || o["fromMode"] != "prompting"
        || o["verifiedLocal"] != true
        || !crate::viewer::is_uuid(mid)
        || o["from"] != address(mid)
        || expected.is_some_and(|id| id != mid || pid != std::process::id())
    {
        return None;
    }
    o["body"].as_str().filter(|s| !s.trim().is_empty())
}

/// How much of a transcript's end [`awaits_person`] reads: the closing
/// assistant message and the records after it.
#[cfg(any(target_os = "macos", test))]
const QUESTION_TAIL: u64 = 256 * 1024;

/// Whether the conversation's last turn ended by asking the person
/// something in plain text, the closing question Claude Desktop draws
/// buttons for without a card: its final assistant text, with no tool call
/// or prompt after it, ends in a question mark. Cards are read with
/// [`crate::claude_cards::awaits_person`]. A peer message is another
/// program's, not the person's own input, and an agent rightly refuses to
/// take a decision or a consent from it, so the answer is typed into the
/// conversation as the person instead (ADR 0006). Unreadable means no.
/// Built for macOS and tests only: its readers, End process and the
/// writer, are macOS-only.
#[cfg(any(target_os = "macos", test))]
pub(crate) fn awaits_person(transcript: &std::path::Path) -> bool {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let Ok(mut file) = std::fs::File::open(transcript) else {
        return false;
    };
    let len = file.metadata().map(|m| m.len()).unwrap_or(0);
    let start = len.saturating_sub(QUESTION_TAIL);
    let mut bytes = Vec::new();
    if file.seek(SeekFrom::Start(start)).is_err() || file.read_to_end(&mut bytes).is_err() {
        return false;
    }
    let text = String::from_utf8_lossy(&bytes);
    let mut lines = text.lines();
    if start > 0 {
        // The first line read is the end of a record.
        lines.next();
    }
    for line in lines.rev() {
        let Ok(record) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        if record["isSidechain"] == true {
            continue;
        }
        match record["type"].as_str() {
            // The person, a peer or a tool result spoke after it.
            Some("user") => return false,
            Some("assistant") => {
                let Some(blocks) = record["message"]["content"].as_array() else {
                    continue;
                };
                if blocks.iter().any(|b| b["type"] == "tool_use") {
                    return false;
                }
                // A record with only thinking says nothing to the person.
                if let Some(text) = blocks
                    .iter()
                    .rev()
                    .find_map(|b| (b["type"] == "text").then(|| b["text"].as_str()).flatten())
                {
                    return asks(text);
                }
            }
            _ => {}
        }
    }
    false
}

/// The text's last character, past closing quotes, brackets and Markdown
/// emphasis, is a question mark.
#[cfg(any(target_os = "macos", test))]
fn asks(text: &str) -> bool {
    text.trim_end()
        .trim_end_matches(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '*' | '_' | '`' | '"' | '\'' | '”' | '’' | ')' | '）' | '」' | '』'
                )
        })
        .ends_with(['?', '？'])
}

#[cfg(target_os = "macos")]
mod writer;

#[cfg(target_os = "macos")]
pub use writer::{ClaudePeer, PeerSend};
#[cfg(target_os = "macos")]
pub(crate) use writer::{Scan, scan_registry};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    const SID: &str = "11111111-1111-4111-8111-111111111111";
    const MID: &str = "22222222-2222-4222-8222-222222222222";

    fn event() -> Value {
        json!({"type":"user","message":{"role":"user","content":"internal envelope"},
            "entrypoint":"claude-desktop","sessionId":SID,"turnOrigin":"peer","isMeta":true,
            "isSidechain":false,"origin":{"kind":"peer","verifiedLocal":true,"verifiedPeerPid":std::process::id(),
            "fromMode":"prompting","name":"Muster","body":"sample","msg_id":MID,"from":address(MID)}})
    }

    fn transcript(records: &[Value]) -> tempfile::NamedTempFile {
        use std::io::Write;
        let mut f = tempfile::NamedTempFile::new().unwrap();
        for r in records {
            writeln!(f, "{r}").unwrap();
        }
        f
    }

    fn said(text: &str) -> Value {
        json!({"type":"assistant","isSidechain":false,
            "message":{"role":"assistant","content":[{"type":"text","text":text}]}})
    }

    /// The screenshot's case: the agent asked for a decision and stopped.
    #[test]
    fn a_turn_that_ends_with_a_question_awaits_the_person() {
        let asked = transcript(&[
            json!({"type":"user","isSidechain":false,"message":{"role":"user","content":"flash it"}}),
            said("The image is ready.\n\nShall I upload it to the example device?"),
            json!({"type":"system","subtype":"turn_duration","isSidechain":false}),
        ]);
        assert!(awaits_person(asked.path()));
        for closing in [
            "要我把固件升到测试版吗？",
            "Want me to continue?**",
            "Which one (`a` or `b`)?\n",
            "Ready? Then I will start.",
        ] {
            let f = transcript(&[said(closing)]);
            assert_eq!(
                awaits_person(f.path()),
                !closing.ends_with("start."),
                "{closing}"
            );
        }
    }

    #[test]
    fn a_turn_that_goes_on_or_was_answered_does_not() {
        let question = said("Proceed?");
        let thinking = json!({"type":"assistant","isSidechain":false,
            "message":{"role":"assistant","content":[{"type":"thinking","thinking":"next?"}]}});
        let tool = json!({"type":"assistant","isSidechain":false,
            "message":{"role":"assistant","content":[{"type":"tool_use","id":"t1","name":"Bash"}]}});
        let side = json!({"type":"assistant","isSidechain":true,
            "message":{"role":"assistant","content":[{"type":"text","text":"Sub-question?"}]}});
        assert!(awaits_person(
            transcript(&[question.clone(), thinking.clone()]).path()
        ));
        assert!(awaits_person(
            transcript(&[question.clone(), side.clone()]).path()
        ));
        assert!(!awaits_person(transcript(&[question.clone(), tool]).path()));
        assert!(!awaits_person(
            transcript(&[question.clone(), event()]).path()
        ));
        assert!(!awaits_person(transcript(&[said("Done."), side]).path()));
        assert!(!awaits_person(transcript(&[]).path()));
        assert!(!awaits_person(std::path::Path::new(
            "/nonexistent/example.jsonl"
        )));
    }

    #[test]
    fn requires_local_peer_origin_and_exact_session() {
        let e = event();
        assert_eq!(prompt(&e, SID, Some(MID)), Some("sample"));
        assert!(prompt(&e, MID, None).is_none());
        assert!(prompt(&e, SID, Some(SID)).is_none());
        for (path, value) in [
            ("/isSidechain", json!(true)),
            ("/entrypoint", json!("cli")),
            ("/message/role", json!("assistant")),
            ("/origin/verifiedLocal", json!(false)),
            ("/origin/from", json!("uds:/tmp/other.sock")),
            ("/origin/name", json!("other")),
            ("/origin/kind", json!("local")),
            ("/turnOrigin", json!("other")),
            ("/origin/fromMode", json!("auto")),
        ] {
            let mut other = e.clone();
            *other.pointer_mut(path).unwrap() = value;
            assert!(prompt(&other, SID, None).is_none(), "{path}");
        }
    }

    #[test]
    fn desktop_history_projects_body_only_and_ignores_other_metadata() {
        use crate::{
            model::{Role, SessionMeta},
            viewer::Discovered,
        };
        let mut other = event();
        other["origin"]["verifiedLocal"] = false.into();
        let provider = crate::claude::PROVIDER;
        let mut d = Discovered {
            id: SID.into(),
            provider,
            path: "example.jsonl".into(),
            modified: std::time::SystemTime::now(),
            size: 0,
            hidden: false,
            archived: false,
            parent_id: None,
            relation: "",
            meta: SessionMeta::default(),
            custom_title: false,
            entrypoint: Some("claude-desktop".into()),
            launch: "desktop",
            muster_archivable: false,
        };
        let (records, hooks) = provider.jsonl().unwrap();
        let messages = |d: &Discovered| {
            let mut reader = crate::jsonl::Reader::new(provider, records, hooks, d.meta.clone());
            reader.bind_local(d);
            reader.read(&[(1, other.clone()), (2, event())]).0
        };
        let shown = messages(&d);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].role, Role::User);
        assert_eq!(shown[0].text, "sample");
        d.launch = "cli";
        assert!(messages(&d).is_empty());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn only_a_fresh_matching_peer_record_releases_the_named_write() {
        use crate::{
            receipt::Receipt,
            unconfirmed::{Origin, WriteGuard},
        };
        use std::io::Write;
        let mut f = tempfile::NamedTempFile::new().unwrap();
        writeln!(f, "{}", event()).unwrap();
        let receipt = Receipt::for_peer(f.path(), "sample", SID.into(), MID.into()).unwrap();
        let guard = WriteGuard::default();
        let origin = Origin::now("send");
        guard.arm(origin.clone(), Some(receipt), None).unwrap();
        let mut wrong_pid = event();
        wrong_pid["origin"]["verifiedPeerPid"] = (std::process::id() + 1).into();
        let mut other = event();
        other["origin"]["body"] = "other".into();
        for r in [
            json!({"type":"queue-operation","operation":"enqueue","content":"sample"}),
            json!({"type":"user","message":{"role":"user","content":"sample"}}),
            wrong_pid,
            other,
        ] {
            writeln!(f, "{r}").unwrap();
            assert!(!guard.confirmed_operation(&origin.token()));
            assert!(guard.admit().is_err());
        }
        writeln!(f, "{}", event()).unwrap();
        assert!(!guard.confirmed_operation("different"));
        assert!(guard.confirmed_operation(&origin.token()));
        guard.admit().unwrap();
    }
}
