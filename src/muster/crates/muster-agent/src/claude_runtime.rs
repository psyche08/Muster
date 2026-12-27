//! Read-only Claude desktop worker registrations; never an input authority.
use crate::{
    controller::{ProcessIdentity, ProcessState},
    model::SessionState,
};
use serde_json::Value;

pub struct Registration {
    pub session: String,
    /// The registered worker. `start` is in microseconds since 1970 on every
    /// host, as `AgentService::observe_runtime` takes it.
    pub process: ProcessIdentity,
    /// A Windows worker's `procStart` as registered: its launch as a
    /// FILETIME, the very value Windows keeps for the process. `None` on a
    /// Mac.
    pub filetime: Option<u64>,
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

/// The hosts whose registrations a reader takes. Claude Code names the
/// place where a pid means something in `pidDomain`: a home folder can be
/// shared or copied, and another machine's pid says nothing here.
pub enum PidDomain {
    /// `darwin`; `procStart` is `ps lstart` in UTC.
    Mac,
    /// `win32:<host name>`; `procStart` is a FILETIME in decimal. The names
    /// of this PC, in any case: Claude Code writes them in lower case.
    Windows(Vec<String>),
}

impl PidDomain {
    fn holds(&self, domain: &str) -> bool {
        match self {
            Self::Mac => domain == "darwin",
            Self::Windows(names) => domain.strip_prefix("win32:").is_some_and(|host| {
                !host.is_empty()
                    && names
                        .iter()
                        .any(|name| name.to_lowercase() == host.to_lowercase())
            }),
        }
    }
}

/// 1970 as a FILETIME: 100 ns units since 1601.
const FILETIME_1970: u64 = 116_444_736_000_000_000;
/// 2100 as a FILETIME. .NET's ticks, the other 100 ns count a Windows
/// program has, start in the year 1 and lie far beyond it.
const FILETIME_2100: u64 = 157_469_184_000_000_000;

/// A FILETIME in microseconds since 1970; `None` for a number that is not
/// one of a process that can run today.
pub fn filetime_micros(filetime: u64) -> Option<u64> {
    (FILETIME_1970..FILETIME_2100)
        .contains(&filetime)
        .then(|| (filetime - FILETIME_1970) / 10)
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

    /// The registered worker's process state on a Windows host. `running` is
    /// the launch of the process that has the pid now, as a FILETIME, and
    /// `verified` whether that process is Claude Code's signed executable;
    /// it is asked only about the registered launch. `None` leaves the
    /// session as it is without a registration: an executable that is not
    /// Claude Code's proves nothing about it.
    pub fn windows_state(
        &self,
        running: Result<Option<u64>, ()>,
        verified: impl FnOnce() -> bool,
    ) -> Option<ProcessState> {
        let registered = ProcessIdentity {
            pid: self.process.pid,
            start: self.filetime?,
        };
        match registered.observe(running) {
            ProcessState::Running => verified().then_some(ProcessState::Running),
            other => Some(other),
        }
    }
}

/// Reads the registration of worker `pid`; `None` for one that is not a
/// desktop worker's, is malformed, or belongs to another host than `here`.
pub fn parse(bytes: &[u8], pid: u32, here: &PidDomain) -> Option<Registration> {
    let r: Value = serde_json::from_slice(bytes).ok()?;
    if r["pid"].as_u64()? != u64::from(pid)
        || r["entrypoint"] != "claude-desktop"
        || !here.holds(r["pidDomain"].as_str()?)
    {
        return None;
    }
    let session = r["sessionId"].as_str()?;
    if !crate::viewer::is_uuid(session) {
        return None;
    }
    let started = r["procStart"].as_str()?;
    let (start, filetime) = match here {
        PidDomain::Mac => (lstart_micros(started)?, None),
        PidDomain::Windows(_) => {
            if !started.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            let filetime = started.parse().ok()?;
            (filetime_micros(filetime)?, Some(filetime))
        }
    };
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
        filetime,
        activity,
        status_unix,
        interactive: r["kind"] == "interactive",
        socket_path: r["messagingSocketPath"].as_str().map(str::to_owned),
        quiet_children: None,
    })
}

/// Claude records ps lstart in UTC, independent of the desktop timezone.
fn lstart_micros(started: &str) -> Option<u64> {
    let format = time::format_description::parse("[weekday repr:short] [month repr:short] [day padding:space] [hour]:[minute]:[second] [year]").ok()?;
    let started = time::PrimitiveDateTime::parse(started, &format)
        .ok()?
        .assume_utc()
        .unix_timestamp();
    u64::try_from(started).ok()?.checked_mul(1_000_000)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ties_session_to_pid_and_utc_launch_not_desktop_uptime() {
        let mut r = serde_json::json!({"pid":42,"sessionId":"77d21975-c3ee-410a-b515-a4929b11cc2b", "entrypoint":"claude-desktop", "pidDomain":"darwin", "procStart":"Tue Sep 29 01:28:03 2026", "status":"busy", "statusUpdatedAt":1790650649543_u64});
        let parse_value =
            |r: &Value, pid| parse(&serde_json::to_vec(r).unwrap(), pid, &PidDomain::Mac);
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
        let read = |r: &Value| parse(&serde_json::to_vec(r).unwrap(), 42, &PidDomain::Mac).unwrap();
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
                parse(&serde_json::to_vec(&bad).unwrap(), 42, &PidDomain::Mac).is_none(),
                "{field}"
            );
        }
        assert_eq!(endpoint(7), "/tmp/cc-socks/7.sock");
    }

    /// 2026-09-29T01:28:03Z and 1,234,567 more units of 100 ns.
    const FILETIME: u64 = 134_351_188_831_234_567;

    fn windows() -> Value {
        serde_json::json!({"pid":42,"sessionId":"77D21975-C3EE-410A-B515-A4929B11CC2B",
            "entrypoint":"claude-desktop","pidDomain":"win32:example-pc",
            "procStart":FILETIME.to_string(),"status":"idle",
            "statusUpdatedAt":1790650649543_u64,"kind":"interactive",
            "messagingSocketPath":"\\\\.\\pipe\\LOCAL\\cc-msg-example"})
    }

    fn read_windows(r: &Value) -> Option<Registration> {
        let here = PidDomain::Windows(vec!["Example-PC".into(), "EXAMPLE-PC".into()]);
        parse(&serde_json::to_vec(r).unwrap(), 42, &here)
    }

    /// A Windows worker registers its launch as the FILETIME Windows keeps
    /// for the process. The exact value stays for the identity check, and
    /// `start` is in the unit every host reports.
    #[test]
    fn reads_a_windows_workers_filetime() {
        let mut r = windows();
        let found = read_windows(&r).unwrap();
        assert_eq!(found.session, "77d21975-c3ee-410a-b515-a4929b11cc2b");
        assert_eq!(found.filetime, Some(FILETIME));
        assert_eq!(
            found.process,
            ProcessIdentity {
                pid: 42,
                start: crate::model::parse_ts("2026-09-29T01:28:03Z") * 1_000_000 + 123_456,
            }
        );
        assert_eq!(found.activity, SessionState::Idle);
        assert_eq!(found.status_unix, 1_790_650_649);
        for (status, activity) in [
            ("busy", SessionState::Running),
            ("waiting", SessionState::WaitingApproval),
            ("other", SessionState::Unknown),
        ] {
            r["status"] = status.into();
            assert_eq!(read_windows(&r).unwrap().activity, activity, "{status}");
        }
    }

    /// End process stays a Mac's (ADR 0008): a Windows worker's peer is a
    /// named pipe, which is never the socket End asks for.
    #[test]
    fn a_windows_worker_is_never_offered_to_end_process() {
        assert!(!read_windows(&windows()).unwrap().own_interactive());
    }

    /// Each host reads its own registrations only, and only the start time
    /// its own Claude Code writes.
    #[test]
    fn refuses_another_hosts_registration_and_any_other_start_time() {
        for (field, value) in [
            ("pidDomain", serde_json::json!("win32:other-pc")),
            ("pidDomain", serde_json::json!("win32:")),
            ("pidDomain", serde_json::json!("win32")),
            ("pidDomain", serde_json::json!("example-pc")),
            ("pidDomain", serde_json::json!("darwin")),
            ("pidDomain", Value::Null),
            ("procStart", serde_json::json!("Tue Sep 29 01:28:03 2026")),
            // .NET ticks of the same moment, microseconds and milliseconds.
            ("procStart", serde_json::json!("639262420831234567")),
            ("procStart", serde_json::json!("1790645283123456")),
            ("procStart", serde_json::json!("1790645283123")),
            ("procStart", serde_json::json!("+134351188831234567")),
            ("procStart", serde_json::json!("-1")),
            ("procStart", serde_json::json!("")),
            ("procStart", serde_json::json!(FILETIME)),
            ("procStart", Value::Null),
            ("entrypoint", serde_json::json!("cli")),
            ("pid", serde_json::json!(43)),
        ] {
            let mut bad = windows();
            bad[field] = value;
            assert!(read_windows(&bad).is_none(), "{field}: {}", bad[field]);
        }
        // A PC that cannot read its own name takes none, and a Mac takes no
        // PC's.
        let bytes = serde_json::to_vec(&windows()).unwrap();
        for here in [
            PidDomain::Windows(vec![]),
            PidDomain::Windows(vec![String::new()]),
            PidDomain::Mac,
        ] {
            assert!(parse(&bytes, 42, &here).is_none());
        }
    }

    /// The identity check of a Windows host: the pid and the exact launch,
    /// then the executable. Whatever is not known stays unknown.
    #[test]
    fn a_windows_worker_runs_only_as_the_exact_verified_launch() {
        let worker = read_windows(&windows()).unwrap();
        let never = || -> bool { panic!("another launch is not asked for its signature") };
        assert_eq!(
            worker.windows_state(Ok(Some(FILETIME)), || true),
            Some(ProcessState::Running)
        );
        assert_eq!(worker.windows_state(Ok(Some(FILETIME)), || false), None);
        // The next 100 ns is another launch of the same pid.
        for reused in [FILETIME + 1, FILETIME - 1] {
            assert_eq!(
                worker.windows_state(Ok(Some(reused)), never),
                Some(ProcessState::Ended)
            );
        }
        assert_eq!(
            worker.windows_state(Ok(None), never),
            Some(ProcessState::Ended)
        );
        assert_eq!(
            worker.windows_state(Err(()), never),
            Some(ProcessState::Unknown)
        );
        let mac = Registration {
            filetime: None,
            ..worker
        };
        assert_eq!(mac.windows_state(Ok(Some(FILETIME)), never), None);
    }
}
