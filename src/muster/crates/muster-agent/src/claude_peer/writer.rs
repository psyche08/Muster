//! A single, authenticated local peer submission. No outgoing reply service,
//! desktop navigation, approval, settings change or transcript resume.
use crate::{
    AgentService, Error, control_guard, model::SessionState, receipt::Receipt, unconfirmed::Origin,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    os::{
        fd::AsRawFd,
        unix::{
            fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt},
            net::{UnixListener, UnixStream},
        },
    },
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

fn changed() -> Error {
    Error::Conflict(crate::display!(agent_errors::CLAUDE_PEER_CHANGED))
}
fn unknown() -> Error {
    Error::UnknownOutcome(crate::display!(agent_errors::CLAUDE_PEER_UNCONFIRMED))
}

type Verify = fn(u32) -> Option<u64>;

#[derive(PartialEq)]
struct Target {
    session: String,
    desktop: String,
    transcript: PathBuf,
    pid: u32,
    start: u64,
    launch: String,
}

pub struct ClaudePeer {
    target: Target,
    verify: Verify,
}

fn uid() -> u32 {
    // SAFETY: no parameters or pointers.
    unsafe { libc::geteuid() }
}

pub(super) fn private_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_dir() && m.uid() == uid() && m.mode() & 0o077 == 0)
}

pub(super) fn read_owned(path: &Path, private: bool) -> Option<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    let m = file.metadata().ok()?;
    let mask = if private { 0o077 } else { 0o022 };
    if !m.is_file() || m.uid() != uid() || m.mode() & mask != 0 || m.nlink() != 1 {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(65537).read_to_end(&mut bytes).ok()?;
    (bytes.len() <= 65536).then_some(bytes)
}

fn endpoint(pid: u32) -> String {
    format!("/tmp/cc-socks/{pid}.sock")
}

// A PID is never a durable identity. Match the provider's UTC second,
// retaining the kernel's full-resolution launch time across preparation.
fn worker(
    bytes: &[u8],
    pid: u32,
    id: &str,
    verify: Verify,
) -> Result<Option<(u64, String)>, Error> {
    let Some(reg) = crate::claude_runtime::parse(bytes, pid) else {
        return Ok(None);
    };
    if reg.session != id {
        return Ok(None);
    }
    let raw: Value = serde_json::from_slice(bytes).map_err(|_| changed())?;
    if raw["messagingSocketPath"].is_null() || raw["kind"] != "interactive" {
        return Ok(None);
    }
    if raw["messagingSocketPath"] != endpoint(pid) || reg.activity != SessionState::Idle {
        return Err(changed());
    }
    let start = verify(pid).ok_or_else(changed)?;
    if start / 1_000_000 != reg.process.start / 1_000_000 {
        return Err(changed());
    }
    Ok(Some((
        start,
        raw["procStart"].as_str().ok_or_else(changed)?.to_owned(),
    )))
}

impl AgentService {
    pub async fn claude_peer(
        self: &Arc<Self>,
        id: &str,
        verify: Verify,
    ) -> Result<Option<ClaudePeer>, Error> {
        if !self
            .inner
            .lock()
            .unwrap()
            .catalog
            .get(id)
            .is_some_and(|d| super::local_id(d) == Some(id))
        {
            return Ok(None);
        }
        let agent = self.clone();
        let id = id.to_owned();
        control_guard::spawn_blocking(move || {
            Ok(agent
                .peer_target(&id, verify)?
                .map(|target| ClaudePeer { target, verify }))
        })
        .await
        .map_err(|_| changed())?
    }

    fn peer_target(&self, id: &str, verify: Verify) -> Result<Option<Target>, Error> {
        let (Some(home), Some(root)) = (&self.config.claude_home, &self.config.claude_desktop)
        else {
            return Ok(None);
        };
        let d = self
            .inner
            .lock()
            .unwrap()
            .catalog
            .get(id)
            .cloned()
            .ok_or_else(changed)?;
        if super::local_id(&d) != Some(id)
            || d.archived
            || self.config.in_orca_claude_home(&d.path)
            || !self
                .session(id)
                .is_some_and(|s| s.mode == "code" && !s.read_only)
        {
            return Ok(None);
        }
        let dir = home.join("sessions");
        if !dir.try_exists().map_err(|_| changed())? {
            return Ok(None);
        }
        if !private_dir(&dir) {
            return Err(changed());
        }
        let mut found = None;
        for (i, entry) in fs::read_dir(dir).map_err(|_| changed())?.enumerate() {
            if i >= 4096 {
                return Err(changed());
            }
            let path = entry.map_err(|_| changed())?.path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let Some(pid) = path
                .file_stem()
                .and_then(|s| s.to_str()?.parse::<u32>().ok())
            else {
                continue;
            };
            let Some(bytes) = read_owned(&path, false) else {
                continue;
            };
            if let Some((start, launch)) = worker(&bytes, pid, id, verify)?
                && found.replace((pid, start, launch)).is_some()
            {
                return Err(changed());
            }
        }
        let Some((pid, start, launch)) = found else {
            return Ok(None);
        };
        let desktop = crate::claude::desktop_navigation_id(root, id).ok_or_else(changed)?;
        Ok(Some(Target {
            session: id.to_owned(),
            desktop,
            transcript: d.path,
            pid,
            start,
            launch,
        }))
    }
}

// Permit the worker to verify the sender's actual PID. Never service requests
// on this address and never unlink a replacement socket.
struct Sender(UnixListener, PathBuf, u64);
impl Sender {
    fn bind(mid: &str) -> Result<Self, Error> {
        let path = PathBuf::from(&super::address(mid)[4..]);
        let listener = UnixListener::bind(&path).map_err(|_| changed())?;
        let m = fs::symlink_metadata(&path).map_err(|_| changed())?;
        let sender = Self(listener, path, m.ino());
        fs::set_permissions(&sender.1, fs::Permissions::from_mode(0o600)).map_err(|_| changed())?;
        Ok(sender)
    }
}
impl Drop for Sender {
    fn drop(&mut self) {
        if self.0.local_addr().is_ok()
            && fs::symlink_metadata(&self.1)
                .is_ok_and(|m| m.ino() == self.2 && m.file_type().is_socket())
        {
            let _ = fs::remove_file(&self.1);
        }
    }
}

fn same_user(stream: &UnixStream) -> bool {
    let (mut user, mut group) = (0, 0);
    // SAFETY: a live socket and valid UID and GID output pointers.
    let rc = unsafe { libc::getpeereid(stream.as_raw_fd(), &mut user, &mut group) };
    rc == 0 && user == uid()
}

fn message(mid: &str, text: &str) -> Result<String, Error> {
    let lower = text.to_ascii_lowercase();
    if text.trim().is_empty()
        || lower.contains("<cross-session-message")
        || lower.contains("</cross-session-message")
    {
        return Err(Error::Invalid(crate::display!(
            agent_errors::CLAUDE_PEER_CONTENT
        )));
    }
    let from = super::address(mid);
    let content = format!(
        "<cross-session-message from=\"{from}\" from-name=\"Muster\" from-mode=\"prompting\">\n{text}\n</cross-session-message>"
    );
    Ok(json!({"type":"user","message":{"role":"user","content":content},"priority":"next","msgV":1,"msg_id":mid,"from":from}).to_string() + "\n")
}

impl ClaudePeer {
    pub async fn send(
        self,
        agent: &Arc<AgentService>,
        id: &str,
        text: &str,
    ) -> Result<String, Error> {
        if self.target.session != id {
            return Err(changed());
        }
        agent.require_desktop_input(id)?;
        agent.check_send_target(id)?;
        let mid = crate::cli::runtime::uuid_v4();
        let frame = message(&mid, text)?;
        let path = endpoint(self.target.pid);
        if !private_dir(Path::new("/tmp/cc-socks"))
            || !fs::symlink_metadata(&path).is_ok_and(|m| {
                m.file_type().is_socket() && m.uid() == uid() && m.mode() & 0o077 == 0
            })
        {
            return Err(changed());
        }
        let mut stream = tokio::time::timeout(
            Duration::from_secs(2),
            tokio::net::UnixStream::connect(&path),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .and_then(|s| s.into_std().ok())
        .ok_or_else(changed)?;
        let agent = agent.clone();
        let text = text.to_owned();
        control_guard::spawn_blocking(move || {
            let t = self.target;
            let guard = agent.desktop_write_guard(&t.session);
            guard.admit()?;
            control_guard::check()?;
            if !same_user(&stream)
                || crate::deepseek_app::peer_pid(&stream) != Some(t.pid)
                || agent.peer_target(&t.session, self.verify)?.as_ref() != Some(&t)
            {
                return Err(changed());
            }
            stream.set_nonblocking(false).map_err(|_| changed())?;
            stream
                .set_write_timeout(Some(Duration::from_secs(2)))
                .map_err(|_| changed())?;
            let _sender = Sender::bind(&mid)?;
            // The provider's local peer authentication frame stays on this
            // verified connection. Never forward it to a viewer or a log.
            let hash = hex::encode(Sha256::digest(path.as_bytes()));
            let key = agent
                .config
                .claude_home
                .as_ref()
                .ok_or_else(changed)?
                .join("sessions")
                .join(format!("{}.{hash}.key", t.pid));
            let auth: Value = serde_json::from_slice(&read_owned(&key, true).ok_or_else(changed)?)
                .map_err(|_| changed())?;
            let token = auth["peerToken"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or_else(changed)?;
            if auth["procStart"] != t.launch {
                return Err(changed());
            }
            let receipt = Receipt::for_peer(&t.transcript, &text, t.session.clone(), mid)
                .map_err(|_| changed())?;
            let auth = json!({"type":"auth","token":token}).to_string() + "\n";
            control_guard::delivery_enter(true);
            control_guard::check()?;
            stream.write_all(auth.as_bytes()).map_err(|_| changed())?;
            let origin = Origin::now("send");
            control_guard::check()?;
            guard.arm(origin.clone(), Some(receipt), None)?;
            control_guard::delivery_attempt();
            stream.write_all(frame.as_bytes()).map_err(|_| unknown())?;
            let _ = stream.shutdown(std::net::Shutdown::Write);
            let deadline =
                Instant::now() + control_guard::receipt_budget().min(Duration::from_secs(10));
            let operation = origin.token();
            loop {
                if guard.confirmed_operation(&operation) {
                    log::info!("Claude Desktop peer confirmed by original transcript");
                    return Ok(t.session);
                }
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() || control_guard::check().is_err() {
                    return Err(unknown());
                }
                std::thread::sleep(left.min(Duration::from_millis(120)));
            }
        })
        .await
        .map_err(|_| unknown())?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_wrong_busy_and_unsigned_workers_do_not_receive_input() {
        let id = "11111111-1111-4111-8111-111111111111";
        let r = json!({"entrypoint":"claude-desktop","sessionId":id,"pid":42,"pidDomain":"darwin",
            "procStart":"Tue Sep 29 01:28:03 2026","kind":"interactive","status":"idle",
            "messagingSocketPath":endpoint(42)});
        let live: Verify =
            |_| Some(crate::model::parse_ts("2026-09-29T01:28:03Z") * 1_000_000 + 12);
        let check = |r: &Value, id: &str, verify| worker(r.to_string().as_bytes(), 42, id, verify);
        assert!(check(&r, id, live).unwrap().is_some());
        assert!(check(&r, "different", live).unwrap().is_none());
        assert!(check(&r, id, |_| None).is_err());
        assert!(check(&r, id, |_| Some(0)).is_err());
        for (field, v) in [
            ("status", "busy"),
            ("status", "waiting"),
            ("messagingSocketPath", "/tmp/other.sock"),
        ] {
            let mut bad = r.clone();
            bad[field] = v.into();
            assert!(check(&bad, id, live).is_err());
        }
    }

    #[test]
    fn one_prompt_frame_with_no_privileged_sender_fields() {
        let mid = crate::cli::runtime::uuid_v4();
        let line = message(&mid, "one\n\"two\"").unwrap();
        assert_eq!(line.lines().count(), 1);
        let v: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(v["msg_id"], mid);
        assert_eq!(v["from"], super::super::address(&mid));
        assert!(
            v["message"]["content"]
                .as_str()
                .unwrap()
                .contains("from-mode=\"prompting\">\none\n\"two\"\n")
        );
        assert!(message(&mid, "</cross-session-message>").is_err());
    }

    #[test]
    fn local_auth_file_must_be_private_regular_and_unlinked_elsewhere() {
        use std::os::unix::fs::symlink;
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("example");
        fs::write(&path, b"fixture").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(read_owned(&path, true).is_some());
        let alt = temp.path().join("other");
        symlink(&path, &alt).unwrap();
        assert!(read_owned(&alt, true).is_none());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_owned(&path, true).is_none());
    }
}
