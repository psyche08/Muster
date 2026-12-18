//! Read-only Claude desktop worker registrations; never an input authority.
use crate::{controller::ProcessIdentity, model::SessionState};
use serde_json::Value;

pub struct Registration {
    pub session: String,
    pub process: ProcessIdentity,
    pub activity: SessionState,
    /// `statusUpdatedAt` in unix seconds: when `status` last changed. 0 when
    /// the registration does not say, which never counts as long ago.
    pub status_unix: u64,
    /// `kind` is `interactive`: the worker of a conversation the app shows,
    /// not a background one.
    pub interactive: bool,
    /// `messagingSocketPath` as registered, if any.
    pub socket_path: Option<String>,
    /// Whether every child of the verified worker is git's fsmonitor
    /// wrapper, which exits with it (ADR 0008). `parse` never knows: only
    /// the platform's process probe sets it, and `None` means unknown.
    pub quiet_children: Option<bool>,
}

/// The peer socket a worker with `pid` registers for itself.
pub fn endpoint(pid: u32) -> String {
    format!("/tmp/cc-socks/{pid}.sock")
}

impl Registration {
    /// An interactive worker that registered its own peer socket, the only
    /// kind whose idle process End process may stop (ADR 0008).
    pub fn own_interactive(&self) -> bool {
        self.interactive && self.socket_path.as_deref() == Some(endpoint(self.process.pid).as_str())
    }

    /// When the worker last turned idle, in unix seconds; `None` unless it
    /// is idle and says when.
    pub fn idle_since(&self) -> Option<u64> {
        (self.activity == SessionState::Idle && self.status_unix > 0).then_some(self.status_unix)
    }
}

pub fn parse(bytes: &[u8], pid: u32) -> Option<Registration> {
    let r: Value = serde_json::from_slice(bytes).ok()?;
    if r["pid"].as_u64()? != u64::from(pid)
        || r["entrypoint"] != "claude-desktop"
        || r["pidDomain"] != "darwin"
    {
        return None;
    }
    let session = r["sessionId"].as_str()?;
    if !crate::viewer::is_uuid(session) {
        return None;
    }
    // Claude records ps lstart in UTC, independent of the desktop timezone.
    let format = time::format_description::parse("[weekday repr:short] [month repr:short] [day padding:space] [hour]:[minute]:[second] [year]").ok()?;
    let started = time::PrimitiveDateTime::parse(r["procStart"].as_str()?, &format)
        .ok()?
        .assume_utc()
        .unix_timestamp();
    let start = u64::try_from(started).ok()?.checked_mul(1_000_000)?;
    let status_unix = r["statusUpdatedAt"].as_u64().unwrap_or(0) / 1000;
    let activity = match r["status"].as_str() {
        Some("busy") => SessionState::Running,
        Some("idle") => SessionState::Idle,
        Some("waiting") => SessionState::WaitingApproval,
        _ => SessionState::Unknown,
    };
    Some(Registration {
        session: session.to_ascii_lowercase(),
        process: ProcessIdentity { pid, start },
        activity,
        status_unix,
        interactive: r["kind"] == "interactive",
        socket_path: r["messagingSocketPath"].as_str().map(str::to_owned),
        quiet_children: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ties_session_to_pid_and_utc_launch_not_desktop_uptime() {
        let mut r = serde_json::json!({"pid":42,"sessionId":"77d21975-c3ee-410a-b515-a4929b11cc2b", "entrypoint":"claude-desktop", "pidDomain":"darwin", "procStart":"Tue Sep 29 01:28:03 2026", "status":"busy", "statusUpdatedAt":1790650649543_u64});
        let parse_value = |r: &Value, pid| parse(&serde_json::to_vec(r).unwrap(), pid);
        let found = parse_value(&r, 42).unwrap();
        assert_eq!(
            found.process.start,
            crate::model::parse_ts("2026-09-29T01:28:03Z") * 1_000_000
        );
        assert_eq!(found.activity, SessionState::Running);
        assert!(parse_value(&r, 43).is_none());
        r["entrypoint"] = "cli".into();
        assert!(parse_value(&r, 42).is_none());
    }

    /// What End process reads (ADR 0008): the worker's kind, its own peer
    /// socket and when it turned idle. A field that is missing or wrong
    /// reads as the safe answer, never as an idle interactive worker.
    #[test]
    fn reads_kind_socket_and_idle_time_and_fails_closed() {
        let r = serde_json::json!({"pid":42,"sessionId":"77D21975-C3EE-410A-B515-A4929B11CC2B",
            "entrypoint":"claude-desktop","pidDomain":"darwin","procStart":"Tue Sep 29 01:28:03 2026",
            "status":"idle","statusUpdatedAt":1790650649543_u64,"kind":"interactive",
            "messagingSocketPath":"/tmp/cc-socks/42.sock"});
        let read = |r: &Value| parse(&serde_json::to_vec(r).unwrap(), 42).unwrap();
        let found = read(&r);
        assert_eq!(found.session, "77d21975-c3ee-410a-b515-a4929b11cc2b");
        assert!(found.interactive);
        assert_eq!(found.socket_path.as_deref(), Some("/tmp/cc-socks/42.sock"));
        assert!(found.own_interactive());
        assert_eq!(found.idle_since(), Some(1_790_650_649));
        assert_eq!(found.quiet_children, None, "only the platform probe knows");

        for (field, value) in [
            ("kind", serde_json::json!("background")),
            ("kind", Value::Null),
            (
                "messagingSocketPath",
                serde_json::json!("/tmp/cc-socks/43.sock"),
            ),
            (
                "messagingSocketPath",
                serde_json::json!("/tmp/other/42.sock"),
            ),
            ("messagingSocketPath", Value::Null),
            ("messagingSocketPath", serde_json::json!(42)),
        ] {
            let mut bad = r.clone();
            bad[field] = value;
            assert!(!read(&bad).own_interactive(), "{field}: {}", bad[field]);
        }
        for (field, value) in [
            ("status", serde_json::json!("busy")),
            ("status", serde_json::json!("waiting")),
            ("status", serde_json::json!("other")),
            ("statusUpdatedAt", Value::Null),
            ("statusUpdatedAt", serde_json::json!("1790650649543")),
            ("statusUpdatedAt", serde_json::json!(0)),
        ] {
            let mut bad = r.clone();
            bad[field] = value;
            assert_eq!(read(&bad).idle_since(), None, "{field}: {}", bad[field]);
        }
        // The existing identity rules still refuse the whole registration.
        for (field, value) in [
            ("pidDomain", serde_json::json!("linux")),
            ("sessionId", serde_json::json!("not-a-uuid")),
            ("procStart", serde_json::json!("yesterday")),
            ("pid", serde_json::json!(43)),
        ] {
            let mut bad = r.clone();
            bad[field] = value;
            assert!(
                parse(&serde_json::to_vec(&bad).unwrap(), 42).is_none(),
                "{field}"
            );
        }
        assert_eq!(endpoint(7), "/tmp/cc-socks/7.sock");
    }
}
