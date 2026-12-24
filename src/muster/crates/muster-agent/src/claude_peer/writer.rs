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

/// Only a transport loss before submission can offer native input. A
/// rejected or unconfirmed prompt always remains an error.
pub enum PeerSend {
    Confirmed(String),
    UseAccessibility,
}

impl PeerSend {
    /// The callback shares the caller's ledger and is consumed at most once.
    pub async fn finish<E: From<Error>, F: Future<Output = Result<String, E>>>(
        self,
        native: impl FnOnce() -> F,
    ) -> Result<String, E> {
        match self {
            Self::Confirmed(id) => Ok(id),
            Self::UseAccessibility => {
                control_guard::check()?;
                if !control_guard::current_delivery().is_some_and(|d| d.not_started()) {
                    return Err(unknown().into());
                }
                // Construct the navigation future only on fallback. Its size
                // must not grow every daemon RPC stack frame (ADR 0001).
                Box::pin(native()).await
            }
        }
    }
}

fn transport_down(error: &std::io::Error) -> bool {
    use std::io::ErrorKind::*;
    matches!(
        error.kind(),
        NotFound | ConnectionRefused | ConnectionAborted | ConnectionReset | BrokenPipe | TimedOut
    )
}

// None is an absent or unreachable endpoint. A reachable but untrusted
// socket, or a permissions error, cannot authorize a second route.
async fn connect(path: &Path) -> Result<Option<UnixStream>, Error> {
    let parent = path.parent().ok_or_else(changed)?;
    if !private_dir(parent) {
        return Err(changed());
    }
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Ok(m) if m.file_type().is_socket() && m.uid() == uid() && m.mode() & 0o077 == 0 => {}
        _ => return Err(changed()),
    }
    match tokio::time::timeout(
        Duration::from_secs(2),
        tokio::net::UnixStream::connect(path),
    )
    .await
    {
        Err(_) => Ok(None),
        Ok(Err(e)) if transport_down(&e) => Ok(None),
        Ok(Ok(stream)) => stream.into_std().map(Some).map_err(|_| changed()),
        Ok(Err(_)) => Err(changed()),
    }
}

fn uid() -> u32 {
    // SAFETY: no parameters or pointers.
    unsafe { libc::geteuid() }
}

fn private_dir(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .is_ok_and(|m| m.is_dir() && m.uid() == uid() && m.mode() & 0o077 == 0)
}

fn read_owned(path: &Path, private: bool) -> Option<Vec<u8>> {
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
    crate::claude_runtime::endpoint(pid)
}

/// What [`scan_registry`] found in Claude Code's worker registry.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Scan {
    /// No registry folder: no worker is registered.
    Missing,
    /// The folder is not this user's private folder, could not be listed,
    /// or holds more entries than a registry would.
    Untrusted,
    /// The folder was read in full.
    Read {
        /// Each owned `<pid>.json` whose `sessionId` is the session (any
        /// case), with its bytes. Nothing else about it is checked here.
        found: Vec<(u32, Vec<u8>)>,
        /// How many `<pid>.json` files could not be read as this user's
        /// JSON: any of them might also be the session's.
        unreadable: usize,
    },
}

/// Walks the registry folder `dir` (`<claude home>/sessions`) for `session`'s
/// registrations: only in this user's private folder, at most 4096 entries,
/// the pid from each file's name and only files [`read_owned`] accepts.
pub(crate) fn scan_registry(dir: &Path, session: &str) -> Scan {
    match dir.try_exists() {
        Ok(true) => {}
        Ok(false) => return Scan::Missing,
        Err(_) => return Scan::Untrusted,
    }
    if !private_dir(dir) {
        return Scan::Untrusted;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return Scan::Untrusted;
    };
    let (mut found, mut unreadable) = (Vec::new(), 0);
    for (i, entry) in entries.enumerate() {
        if i >= 4096 {
            return Scan::Untrusted;
        }
        let Ok(entry) = entry else {
            return Scan::Untrusted;
        };
        let path = entry.path();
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
            unreadable += 1;
            continue;
        };
        let Ok(record) = serde_json::from_slice::<Value>(&bytes) else {
            unreadable += 1;
            continue;
        };
        if record["sessionId"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case(session))
        {
            found.push((pid, bytes));
        }
    }
    Scan::Read { found, unreadable }
}

/// A registered worker for the session.
#[derive(Debug, PartialEq, Eq)]
enum Worker {
    /// Idle and verified: its kernel launch time and `procStart`.
    Ready(u64, String),
    /// On a turn. It takes no peer message; Claude Desktop queues a typed
    /// one, so the send goes through Accessibility (ADR 0004).
    Busy,
}

// A PID is never a durable identity. Match the provider's UTC second,
// retaining the kernel's full-resolution launch time across preparation.
fn worker(bytes: &[u8], pid: u32, id: &str, verify: Verify) -> Result<Option<Worker>, Error> {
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
    if raw["messagingSocketPath"] != endpoint(pid) {
        return Err(changed());
    }
    if reg.activity == SessionState::Running {
        return Ok(Some(Worker::Busy));
    }
    if reg.activity != SessionState::Idle {
        return Err(changed());
    }
    let start = verify(pid).ok_or_else(changed)?;
    if start / 1_000_000 != reg.process.start / 1_000_000 {
        return Err(changed());
    }
    Ok(Some(Worker::Ready(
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
            || self.orca_only(id)
            || !self
                .session(id)
                .is_some_and(|s| s.mode == "code" && !s.read_only)
        {
            return Ok(None);
        }
        // The person's answer must arrive as theirs: typed into the
        // conversation (AX), not relayed by a peer. Claude Desktop waits for
        // it behind the same cards Muster shows (ADR 0006).
        if self
            .pending(id)
            .iter()
            .any(crate::claude_cards::awaits_person)
            || super::awaits_person(&d.path)
        {
            log::info!("Claude peer not used: the conversation awaits the person's answer");
            return Ok(None);
        }
        let registered = match scan_registry(&home.join("sessions"), id) {
            Scan::Missing => return Ok(None),
            Scan::Untrusted => return Err(changed()),
            // A file it could not read is not one this send relies on.
            Scan::Read { found, .. } => found,
        };
        let mut found = None;
        let mut busy = false;
        for (pid, bytes) in registered {
            match worker(&bytes, pid, id, verify)? {
                Some(Worker::Ready(start, launch)) => {
                    if busy || found.replace((pid, start, launch)).is_some() {
                        return Err(changed());
                    }
                }
                Some(Worker::Busy) => {
                    if busy || found.is_some() {
                        return Err(changed());
                    }
                    busy = true;
                }
                None => {}
            }
        }
        if busy {
            log::info!(
                "Claude peer not used: the session is working on a turn; Accessibility queues the message"
            );
            return Ok(None);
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
    ) -> Result<PeerSend, Error> {
        if self.target.session != id {
            return Err(changed());
        }
        agent.require_desktop_input(id)?;
        agent.check_send_target(id)?;
        let mid = crate::cli::runtime::uuid_v4();
        let frame = message(&mid, text)?;
        let path = endpoint(self.target.pid);
        let stream = connect(Path::new(&path)).await?;
        let agent = agent.clone();
        let text = text.to_owned();
        control_guard::spawn_blocking(move || {
            let t = self.target;
            let guard = agent.desktop_write_guard(&t.session);
            guard.admit()?;
            control_guard::check()?;
            if agent.peer_target(&t.session, self.verify)?.as_ref() != Some(&t) {
                return Err(changed());
            }
            let Some(mut stream) = stream else {
                return Ok(PeerSend::UseAccessibility);
            };
            if !same_user(&stream) || crate::deepseek_app::peer_pid(&stream) != Some(t.pid) {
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
            // This frame contains no prompt. After guard.arm below, even
            // the same socket error must leave the original receipt in place.
            if let Err(e) = stream.write_all(auth.as_bytes()) {
                if transport_down(&e) {
                    control_guard::check()?;
                    if agent.peer_target(&t.session, self.verify)?.as_ref() == Some(&t) {
                        return Ok(PeerSend::UseAccessibility);
                    }
                }
                return Err(changed());
            }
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
                    return Ok(PeerSend::Confirmed(t.session));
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
    #[tokio::test]
    async fn ax_is_lazy_and_requires_a_provably_unsubmitted_delivery() {
        let calls = std::cell::Cell::new(0);
        let native = || async {
            calls.set(calls.get() + 1);
            Ok::<_, Error>("ax".to_owned())
        };
        assert!(PeerSend::UseAccessibility.finish(native).await.is_err());
        control_guard::Delivery::default()
            .scope(async {
                assert_eq!(
                    PeerSend::Confirmed("peer".into())
                        .finish(native)
                        .await
                        .unwrap(),
                    "peer"
                );
                assert_eq!(calls.get(), 0);
                control_guard::delivery_enter(true);
                assert_eq!(
                    PeerSend::UseAccessibility.finish(native).await.unwrap(),
                    "ax"
                );
                control_guard::delivery_attempt();
                assert!(matches!(
                    PeerSend::UseAccessibility.finish(native).await,
                    Err(Error::UnknownOutcome(_))
                ));
                assert_eq!(calls.get(), 1);
            })
            .await;
    }

    #[tokio::test]
    async fn unreachable_private_socket_allows_ax_but_identity_failures_do_not() {
        let temp = tempfile::Builder::new().tempdir_in("/private/tmp").unwrap();
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let path = temp.path().join("peer.sock");
        assert!(connect(&path).await.unwrap().is_none());
        let listener = UnixListener::bind(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(connect(&path).await.unwrap().is_some());
        drop(listener);
        assert!(connect(&path).await.unwrap().is_none());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
        assert!(connect(&path).await.is_err());
        let other = temp.path().join("other");
        std::os::unix::fs::symlink(&path, &other).unwrap();
        assert!(connect(&other).await.is_err());
        assert!(!transport_down(
            &std::io::ErrorKind::PermissionDenied.into()
        ));
    }

    #[test]
    fn stale_wrong_and_unsigned_workers_do_not_receive_input_and_busy_ones_yield_to_ax() {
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
            ("status", "waiting"),
            ("messagingSocketPath", "/tmp/other.sock"),
        ] {
            let mut bad = r.clone();
            bad[field] = v.into();
            assert!(check(&bad, id, live).is_err());
        }
        // A busy worker takes no peer message: the send goes through AX,
        // where Claude Desktop queues it (ADR 0004).
        let mut busy = r.clone();
        busy["status"] = "busy".into();
        assert_eq!(check(&busy, id, live).unwrap(), Some(Worker::Busy));
        let mut moved = busy.clone();
        moved["messagingSocketPath"] = "/tmp/other.sock".into();
        assert!(check(&moved, id, live).is_err());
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

    /// The registry walk End process and the peer share (ADR 0008): only
    /// this user's private folder, the pid from the name, and a count of
    /// `<pid>.json` files it could not read rather than a silent skip.
    #[test]
    fn registry_scan_reads_only_owned_registrations_of_the_session() {
        let id = "11111111-1111-4111-8111-111111111111";
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("sessions");
        assert_eq!(scan_registry(&dir, id), Scan::Missing);
        fs::create_dir(&dir).unwrap();
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let write = |name: &str, body: &str, mode: u32| {
            let path = dir.join(name);
            fs::write(&path, body).unwrap();
            fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        };
        let mine = json!({"sessionId": id.to_ascii_uppercase(), "pid": 42}).to_string();
        write("42.json", &mine, 0o644);
        write("43.json", &json!({"sessionId": "other"}).to_string(), 0o600);
        write("44.txt", &mine, 0o600);
        write("worker.json", &mine, 0o600);
        write("45.json", &mine, 0o666);
        write("46.json", "{not json", 0o600);
        std::os::unix::fs::symlink(dir.join("42.json"), dir.join("47.json")).unwrap();
        assert_eq!(
            scan_registry(&dir, id),
            Scan::Read {
                found: vec![(42, mine.into_bytes())],
                unreadable: 3,
            }
        );
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o750)).unwrap();
        assert_eq!(scan_registry(&dir, id), Scan::Untrusted);
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
        let link = temp.path().join("linked");
        std::os::unix::fs::symlink(&dir, &link).unwrap();
        assert_eq!(scan_registry(&link, id), Scan::Untrusted);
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
