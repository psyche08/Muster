//! Claude Desktop Code peer messages are provider metadata. Project only
//! verified local Muster envelopes in their original desktop transcript.
//! Rendering history never grants input authority (ADR 0477).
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

#[cfg(target_os = "macos")]
pub mod callback;
#[cfg(target_os = "macos")]
mod writer;

#[cfg(target_os = "macos")]
pub use writer::ClaudePeer;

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
