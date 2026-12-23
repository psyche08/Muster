//! Join an already loaded desktop writer, without resuming or subscribing.
//! A connection is consumed by a single ledgered send (ADR 0005).
use crate::{
    AgentService, Error, control_guard,
    unconfirmed::{Origin, WriteGuard},
    viewer::is_uuid,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc, time::Duration};
#[cfg(windows)]
use tokio::net::TcpStream as UnixStream;
#[cfg(target_os = "macos")]
use tokio::net::UnixStream;
use tokio::time::timeout;
use tokio_tungstenite::{WebSocketStream, client_async, tungstenite::Message};

/// Verify the peer before even starting the WebSocket handshake. The launcher
/// supplies its live child's PID. The daemon verifies the installed provider.
#[cfg(target_os = "macos")]
pub async fn connect_owner(path: &Path) -> Option<(UnixStream, u32)> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let meta = tokio::fs::metadata(path).await.ok()?;
    // SAFETY: geteuid takes no arguments and has no preconditions.
    let uid = unsafe { libc::geteuid() };
    if !meta.file_type().is_socket() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
        return None;
    }
    let stream = UnixStream::connect(path).await.ok()?;
    if stream.peer_cred().ok()?.uid() != uid {
        return None;
    }
    let stream = stream.into_std().ok()?;
    let pid = crate::deepseek_app::peer_pid(&stream)?;
    Some((UnixStream::from_std(stream).ok()?, pid))
}

#[cfg(windows)]
pub fn packaged_cli() -> Option<std::path::PathBuf> {
    let [cli] = crate::cli::runtime::program::app_bundled("codex", None)
        .try_into()
        .ok()?;
    Some(cli)
}

/// Winsock supports AF_UNIX. Tokio's Windows stream wrapper registers the
/// connected socket for async I/O. No IP address, TCP bind or port is used.
#[cfg(windows)]
pub async fn connect_owner(path: &Path) -> Option<(UnixStream, u32)> {
    use socket2::{Domain, SockAddr, Socket, Type};
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{SIO_AF_UNIX_GETPEERPID, WSAIoctl};
    let address = SockAddr::unix(path).ok()?;
    let (socket, pid) = tokio::task::spawn_blocking(move || {
        let socket = Socket::new(Domain::UNIX, Type::STREAM, None).ok()?;
        socket.connect(&address).ok()?;
        let mut pid = 0u32;
        let mut bytes = 0;
        // SAFETY: the socket stays open, the ioctl is synchronous, and both
        // output buffers are live for the duration of the call.
        let rc = unsafe {
            WSAIoctl(
                socket.as_raw_socket() as _,
                SIO_AF_UNIX_GETPEERPID,
                std::ptr::null(),
                0,
                (&raw mut pid).cast(),
                size_of_val(&pid) as _,
                &mut bytes,
                std::ptr::null_mut(),
                None,
            )
        };
        // AF_UNIX on Windows can populate the DWORD while reporting zero
        // bytes returned. The zero-initialized output must still be a live PID.
        if rc != 0 || (bytes != 0 && bytes != size_of_val(&pid) as u32) || pid == 0 {
            return None;
        }
        socket.set_nonblocking(true).ok()?;
        Some((socket, pid))
    })
    .await
    .ok()??;
    Some((UnixStream::from_std(socket.into()).ok()?, pid))
}

pub(crate) type Socket = WebSocketStream<UnixStream>;

/// Where a desktop's app-server serves Muster: the opt-in relay first, then
/// the managed daemon (ADR 0005).
pub async fn endpoint(home: &Path) -> (&'static str, std::path::PathBuf) {
    let private = home.join("muster-desktop/owner.sock");
    if tokio::fs::try_exists(&private).await.unwrap_or(false) {
        ("relay", private)
    } else {
        (
            "managed",
            home.join("app-server-control/app-server-control.sock"),
        )
    }
}

/// A verified, initialized connection. `capabilities` is sent as is in
/// `initialize`; frames that arrive before its reply are dropped.
pub(crate) async fn connect(
    path: &Path,
    verify: impl FnOnce(u32) -> bool + Send + 'static,
    capabilities: Option<Value>,
) -> Result<Socket, IpcIssue> {
    let (stream, pid) = connect_owner(path).await.ok_or(IpcIssue::Connection)?;
    if !tokio::task::spawn_blocking(move || verify(pid))
        .await
        .unwrap_or(false)
    {
        return Err(IpcIssue::Identity);
    }
    let (mut socket, _) = client_async("ws://localhost/rpc", stream)
        .await
        .map_err(|_| IpcIssue::Handshake)?;
    let mut params = json!({"clientInfo":{"name":"muster","version":env!("CARGO_PKG_VERSION")}});
    if let Some(capabilities) = capabilities {
        params["capabilities"] = capabilities;
    }
    let message = json!({"id":0,"method":"initialize","params":params});
    socket
        .send(Message::text(message.to_string()))
        .await
        .map_err(|_| IpcIssue::Initialize)?;
    loop {
        let Some(Ok(frame)) = socket.next().await else {
            return Err(IpcIssue::Initialize);
        };
        let Message::Text(text) = frame else { continue };
        let reply: Value = serde_json::from_str(&text).map_err(|_| IpcIssue::Protocol)?;
        if reply.get("method").is_some() || reply["id"] != 0 {
            continue;
        }
        if reply.get("result").is_none() {
            return Err(IpcIssue::Initialize);
        }
        break;
    }
    socket
        .send(Message::text(json!({"method":"initialized"}).to_string()))
        .await
        .map_err(|_| IpcIssue::Initialize)?;
    Ok(socket)
}

/// Diagnostic only. Never use a previous probe to authorize a send.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum IpcIssue {
    NoSocket,
    Connection,
    Identity,
    Handshake,
    Initialize,
    Protocol,
    Timeout,
    Thread,
    NotLoaded,
    Launch,
    NativeDesktop,
    Listener,
    PrivateDirectory,
}

impl IpcIssue {
    pub fn reason(self) -> crate::display_text::Text {
        match self {
            Self::NoSocket => crate::display!(agents::IPC_NO_SOCKET),
            Self::Connection => crate::display!(agents::IPC_CONNECTION),
            Self::Identity => crate::display!(agents::IPC_IDENTITY),
            Self::Handshake => crate::display!(agents::IPC_HANDSHAKE),
            Self::Initialize => crate::display!(agents::IPC_INITIALIZE),
            Self::Protocol => crate::display!(agents::IPC_PROTOCOL),
            Self::Timeout => crate::display!(agents::IPC_TIMEOUT),
            Self::Thread => crate::display!(agents::IPC_THREAD),
            Self::NotLoaded => crate::display!(agents::IPC_NOT_LOADED),
            Self::NativeDesktop => crate::display!(agents::IPC_NATIVE_DESKTOP),
            Self::Launch => crate::display!(agents::IPC_LAUNCH),
            Self::Listener => crate::display!(agents::IPC_LISTENER),
            Self::PrivateDirectory => crate::display!(agents::IPC_PRIVATE_DIRECTORY),
        }
    }
}

pub struct DesktopWriter {
    rpc: Rpc,
    session: String,
    target: Target,
}

#[derive(Debug, PartialEq)]
enum Target {
    Idle,
    Running(String),
}

fn changed() -> Error {
    Error::Conflict(crate::display!(agent_errors::CODEX_OWNER_CHANGED))
}
fn unknown() -> Error {
    Error::UnknownOutcome(crate::display!(agent_errors::CODEX_OWNER_UNCONFIRMED))
}

impl AgentService {
    /// Keep a pending receipt alive across controller replacement, including
    /// an RPC submission made without a visible native controller.
    pub fn desktop_write_guard(&self, id: &str) -> Arc<WriteGuard> {
        let mut guards = self.desktop_writes.lock().unwrap();
        guards.retain(|_, g| Arc::strong_count(g) > 1 || g.is_unconfirmed());
        guards.entry(id.to_owned()).or_default().clone()
    }

    pub(crate) fn pending_desktop_write(&self, id: &str) -> Option<Arc<WriteGuard>> {
        self.desktop_writes
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .filter(|g| g.is_unconfirmed())
    }

    pub(crate) fn desktop_codex(&self, id: &str) -> bool {
        let candidate = is_uuid(id)
            && !self.orca_only(id)
            && self.inner.lock().unwrap().catalog.get(id).is_some_and(|d| {
                d.provider == crate::codex::PROVIDER
                    && !self.config.in_orca_codex_home(&d.path)
                    && d.launch == "desktop"
                    && !d.archived
                    && !d.hidden
                    && d.id == id
            });
        candidate
            && self
                .session(id)
                .is_some_and(|s| s.mode == "code" && !s.read_only)
    }

    pub async fn desktop_writer(
        &self,
        id: &str,
        verify: fn(u32) -> bool,
    ) -> Result<(Option<DesktopWriter>, Option<IpcIssue>), Error> {
        if !self.desktop_codex(id) {
            return Ok((None, None));
        }
        let Some(home) = &self.config.codex_home else {
            return Ok((None, None));
        };
        let (endpoint, path) = endpoint(home).await;
        // Missing daemon or a different runtime: no write has been attempted.
        let discovery = timeout(Duration::from_secs(2), async {
            if matches!(tokio::fs::try_exists(&path).await, Ok(false)) {
                return Err(IpcIssue::NoSocket);
            }
            let mut rpc = Rpc::open(&path, verify).await?;
            let thread = rpc.read(id).await.ok_or(IpcIssue::Thread)?;
            if thread["status"]["type"] == "notLoaded" {
                return Err(IpcIssue::NotLoaded);
            }
            Ok((rpc, thread))
        })
        .await
        .unwrap_or(Err(IpcIssue::Timeout));
        let (mut rpc, thread) = match discovery {
            Ok(ready) => ready,
            Err(reason) => {
                log::info!("Codex desktop IPC skipped endpoint={endpoint} reason={reason:?}");
                return Ok((None, Some(reason)));
            }
        };
        let target = timeout(Duration::from_secs(2), rpc.target(id, &thread))
            .await
            .ok()
            .flatten()
            .ok_or_else(changed)?;
        Ok((
            Some(DesktopWriter {
                rpc,
                session: id.to_owned(),
                target,
            }),
            None,
        ))
    }
}

impl DesktopWriter {
    pub async fn send(
        mut self,
        agent: &Arc<AgentService>,
        id: &str,
        text: &str,
    ) -> Result<String, Error> {
        if self.session != id || text.trim().is_empty() || !agent.desktop_codex(id) {
            return Err(changed());
        }
        agent.require_desktop_input(id)?;
        agent.check_send_target(id)?;
        let guard = agent.desktop_write_guard(id);
        let source = agent.send_receipt_source(id);
        let draft = text.to_owned();
        let pending = guard.clone();
        let receipt = control_guard::spawn_blocking(move || {
            pending.admit()?;
            source(&draft)
        })
        .await
        .map_err(|_| changed())??;
        // The queue, attachments or ledger might have delayed us. Never
        // retarget a steer to a successor turn, or a completed one to idle.
        let current = timeout(Duration::from_secs(2), async {
            let thread = self.rpc.read(id).await?;
            self.rpc.target(id, &thread).await
        })
        .await
        .ok()
        .flatten();
        if current.as_ref() != Some(&self.target) {
            return Err(changed());
        }
        self.submit(text, &guard, Some(receipt)).await?;
        Ok(id.to_owned())
    }

    async fn submit(
        &mut self,
        text: &str,
        guard: &WriteGuard,
        receipt: Option<crate::receipt::Receipt>,
    ) -> Result<(), Error> {
        let mut params = json!({"threadId":self.session,"input":[{"type":"text","text":text}]});
        let method = match &self.target {
            Target::Idle => "turn/start",
            Target::Running(turn) => {
                params["expectedTurnId"] = json!(turn);
                "turn/steer"
            }
        };
        control_guard::delivery_enter(true);
        control_guard::check()?;
        let origin = Origin::now("send");
        guard.arm(origin.clone(), receipt, None)?;
        control_guard::delivery_attempt();
        let result = timeout(Duration::from_secs(8), self.rpc.call(method, params))
            .await
            .ok()
            .flatten();
        let acknowledged = result.is_some_and(|v| match &self.target {
            Target::Idle => {
                v["turn"]["id"].as_str().is_some_and(is_uuid)
                    && matches!(
                        v["turn"]["status"].as_str(),
                        Some("inProgress" | "completed")
                    )
            }
            Target::Running(turn) => v["turnId"] == *turn,
        });
        if acknowledged && guard.confirm_app_server(&origin) {
            log::info!("desktop app-server acknowledged {method}");
            Ok(())
        } else {
            Err(unknown())
        }
    }
}

/// A new, short-lived connection. No subscriptions, resume, or prompt.
/// An empty list is a working listener even before a desktop opens a thread.
pub async fn probe(
    path: &Path,
    verify: impl FnOnce(u32) -> bool + Send + 'static,
) -> Result<(), IpcIssue> {
    timeout(Duration::from_secs(2), async {
        if matches!(tokio::fs::try_exists(path).await, Ok(false)) {
            return Err(IpcIssue::NoSocket);
        }
        let mut rpc = Rpc::open(path, verify).await?;
        let result = rpc
            .call("thread/loaded/list", json!({"limit":1}))
            .await
            .ok_or(IpcIssue::Protocol)?;
        if !result["data"]
            .as_array()
            .is_some_and(|ids| ids.iter().all(Value::is_string))
        {
            return Err(IpcIssue::Protocol);
        }
        Ok(())
    })
    .await
    .unwrap_or(Err(IpcIssue::Timeout))
}

struct Rpc {
    socket: Socket,
    next: u64,
}

impl Rpc {
    async fn open(
        path: &Path,
        verify: impl FnOnce(u32) -> bool + Send + 'static,
    ) -> Result<Self, IpcIssue> {
        Ok(Self {
            socket: connect(path, verify, None).await?,
            next: 0,
        })
    }

    async fn read(&mut self, id: &str) -> Option<Value> {
        let mut value = self
            .call("thread/read", json!({"threadId":id, "includeTurns":false}))
            .await?;
        let t = value.get_mut("thread")?.take();
        (t["id"] == id).then_some(t)
    }

    async fn target(&mut self, id: &str, t: &Value) -> Option<Target> {
        if t["id"] != id
            || t["originator"] != "Codex Desktop"
            || t["source"] != "vscode"
            || t["canAcceptDirectInput"] != true
            || t["ephemeral"] != false
            || !t["attachedToThreadId"].is_null()
        {
            return None;
        }
        match t["status"]["type"].as_str()? {
            "idle" => Some(Target::Idle),
            "active" if t["status"]["activeFlags"].as_array()?.is_empty() => {
                let turns = self
                    .call(
                        "thread/turns/list",
                        json!({"threadId":id,"limit":1,"sortDirection":"desc"}),
                    )
                    .await?;
                let [turn] = turns["data"].as_array()?.as_slice() else {
                    return None;
                };
                let turn_id = turn["id"].as_str()?;
                (turn["status"] == "inProgress" && is_uuid(turn_id))
                    .then(|| Target::Running(turn_id.to_owned()))
            }
            _ => None,
        }
    }

    async fn call(&mut self, method: &str, params: Value) -> Option<Value> {
        self.next += 1;
        let message = json!({"id":self.next,"method":method,"params":params});
        self.socket
            .send(Message::text(message.to_string()))
            .await
            .ok()?;
        while let Some(Ok(frame)) = self.socket.next().await {
            let Message::Text(text) = frame else { continue };
            let mut reply: Value = serde_json::from_str(&text).ok()?;
            if reply.get("method").is_some() || reply["id"] != self.next {
                continue;
            }
            if reply.get("error").is_some() {
                return None;
            }
            return Some(reply.get_mut("result")?.take());
        }
        None
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    use std::os::unix::fs::PermissionsExt;
    #[cfg(target_os = "macos")]
    pub(crate) use tokio::net::UnixListener;

    #[cfg(windows)]
    pub(crate) struct UnixListener(socket2::Socket);
    #[cfg(windows)]
    impl UnixListener {
        pub(crate) fn bind(path: &Path) -> std::io::Result<Self> {
            use socket2::{Domain, SockAddr, Socket, Type};
            let listener = Socket::new(Domain::UNIX, Type::STREAM, None)?;
            listener.bind(&SockAddr::unix(path)?)?;
            listener.listen(4)?;
            Ok(Self(listener))
        }
        pub(crate) async fn accept(&self) -> std::io::Result<(UnixStream, ())> {
            let listener = self.0.try_clone()?;
            listener.set_nonblocking(true)?;
            let (socket, _) = timeout(Duration::from_secs(5), async {
                loop {
                    match listener.accept() {
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            tokio::time::sleep(Duration::from_millis(5)).await
                        }
                        other => return other,
                    }
                }
            })
            .await??;
            socket.set_nonblocking(true)?;
            Ok((UnixStream::from_std(socket.into())?, ()))
        }
    }
    use tokio_tungstenite::accept_async;

    pub(crate) const ID: &str = "00000000-1234-4567-89ab-000000000001";
    const TURN: &str = "00000000-1234-4567-89ab-000000000002";

    fn thread() -> Value {
        json!({"id":ID,"originator":"Codex Desktop","source":"vscode",
            "status":{"type":"idle"},"canAcceptDirectInput":true,"ephemeral":false})
    }

    pub(crate) async fn frame(ws: &mut Socket) -> Value {
        let msg = ws.next().await.unwrap().unwrap();
        serde_json::from_str(msg.to_text().unwrap()).unwrap()
    }

    pub(crate) async fn respond(ws: &mut Socket, method: &str, result: Value) -> Value {
        let call = frame(ws).await;
        assert_eq!(call["method"], method);
        let reply = json!({"id":call["id"],"result":result});
        ws.send(Message::text(reply.to_string())).await.unwrap();
        call["params"].clone()
    }

    pub(crate) async fn fixture() -> (tempfile::TempDir, Arc<AgentService>, UnixListener) {
        let home = tempfile::Builder::new()
            .prefix("owner")
            .tempdir_in(if cfg!(windows) {
                std::env::temp_dir()
            } else {
                "/tmp".into()
            })
            .unwrap();
        let folder = home.path().join("sessions");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(format!("rollout-2026-09-24T10-00-00-{ID}.jsonl"));
        let meta = json!({"type":"session_meta","payload":{"id":ID,"cwd":"/tmp","originator":"Codex Desktop","source":"vscode"}});
        std::fs::write(&file, format!("{meta}\n")).unwrap();
        let dir = home.path().join("app-server-control");
        std::fs::create_dir(&dir).unwrap();
        let path = dir.join("app-server-control.sock");
        let listener = UnixListener::bind(&path).unwrap();
        #[cfg(target_os = "macos")]
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let agent = AgentService::start(crate::AgentConfig {
            codex_home: Some(home.path().to_owned()),
            claude_home: None,
            deepseek_home: None,
            orca: Default::default(),
            claude_desktop: None,
            orca_claude_home: None,
            ..Default::default()
        });
        agent.rescan().await;
        assert!(agent.desktop_codex(ID));
        (home, agent, listener)
    }

    pub(crate) async fn join(listener: UnixListener) -> Socket {
        let (stream, _) = listener.accept().await.unwrap();
        let mut s = accept_async(stream).await.unwrap();
        respond(&mut s, "initialize", json!({})).await;
        assert_eq!(frame(&mut s).await["method"], "initialized");
        s
    }

    pub(crate) fn local(pid: u32) -> bool {
        pid == std::process::id()
    }

    #[tokio::test]
    async fn probe_checks_the_live_protocol_without_loading_a_thread() {
        for (data, expected) in [(json!([]), Ok(())), (json!(false), Err(IpcIssue::Protocol))] {
            let (home, _agent, listener) = fixture().await;
            let path = home
                .path()
                .join("app-server-control/app-server-control.sock");
            let owner = tokio::spawn(async move {
                let mut s = join(listener).await;
                let params = respond(&mut s, "thread/loaded/list", json!({"data":data})).await;
                assert_eq!(params, json!({"limit":1}));
                assert!(!matches!(s.next().await, Some(Ok(Message::Text(_)))));
            });
            assert_eq!(probe(&path, local).await, expected);
            owner.await.unwrap();
        }
    }

    #[tokio::test]
    async fn prefers_the_desktop_relay_over_the_managed_daemon() {
        let (home, agent, _managed) = fixture().await;
        let private = home.path().join("muster-desktop");
        std::fs::create_dir(&private).unwrap();
        let path = private.join("owner.sock");
        let listener = UnixListener::bind(&path).unwrap();
        #[cfg(target_os = "macos")]
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let owner = tokio::spawn(async move {
            let mut s = join(listener).await;
            respond(&mut s, "thread/read", json!({"thread":thread()})).await;
        });
        assert!(agent.desktop_writer(ID, local).await.unwrap().0.is_some());
        owner.await.unwrap();
    }

    #[tokio::test]
    async fn sends_once_on_original_connection_without_resume() {
        let (_dir, agent, listener) = fixture().await;
        let owner = tokio::spawn(async move {
            let mut s = join(listener).await;
            for _ in 0..2 {
                let params = respond(&mut s, "thread/read", json!({"thread":thread()})).await;
                assert_eq!(params["threadId"], ID);
            }
            let params = respond(
                &mut s,
                "turn/start",
                json!({"turn":{"id":TURN,"status":"inProgress"}}),
            )
            .await;
            assert_eq!(
                params,
                json!({"threadId":ID,"input":[{"type":"text","text":"fixture"}]})
            );
            assert!(!matches!(s.next().await, Some(Ok(Message::Text(_)))));
        });
        let writer = agent.desktop_writer(ID, local).await.unwrap().0.unwrap();
        let delivery = control_guard::Delivery::default();
        let result = delivery
            .scope(writer.send(&agent, ID, "fixture"))
            .await
            .unwrap();
        assert_eq!(result, ID);
        assert!(!delivery.not_started());
        assert!(agent.pending_desktop_write(ID).is_none());
        owner.await.unwrap();
    }

    #[tokio::test]
    async fn refuses_other_origins_blocked_input_and_successor_turn() {
        let (_dir, agent, listener) = fixture().await;
        let owner = tokio::spawn(async move {
            let mut s = join(listener).await;
            for tid in [TURN, ID] {
                let mut t = thread();
                t["status"] = json!({"type":"active","activeFlags":[]});
                respond(&mut s, "thread/read", json!({"thread":t})).await;
                let p = respond(
                    &mut s,
                    "thread/turns/list",
                    json!({"data":[{"id":tid,"status":"inProgress"}]}),
                )
                .await;
                assert_eq!(p["threadId"], ID);
            }
            assert!(!matches!(s.next().await, Some(Ok(Message::Text(_)))));
        });
        let mut writer = agent.desktop_writer(ID, local).await.unwrap().0.unwrap();
        for (k, v) in [
            ("id", json!(TURN)),
            ("originator", json!("other")),
            ("canAcceptDirectInput", json!(false)),
            (
                "status",
                json!({"type":"active","activeFlags":["waitingOnApproval"]}),
            ),
            (
                "status",
                json!({"type":"active","activeFlags":["waitingOnUserInput"]}),
            ),
        ] {
            let mut t = thread();
            t[k] = v;
            assert!(writer.rpc.target(ID, &t).await.is_none());
        }
        assert!(matches!(
            writer.send(&agent, ID, "fixture").await,
            Err(Error::Conflict(_))
        ));
        owner.await.unwrap();
    }

    #[tokio::test]
    async fn lost_steer_receipt_blocks_both_routes_and_cancel_prevents_dispatch() {
        let (_dir, agent, listener) = fixture().await;
        let owner = tokio::spawn(async move {
            let mut s = join(listener).await;
            let mut t = thread();
            t["status"] = json!({"type":"active","activeFlags":[]});
            respond(&mut s, "thread/read", json!({"thread":t})).await;
            respond(
                &mut s,
                "thread/turns/list",
                json!({"data":[{"id":TURN,"status":"inProgress"}]}),
            )
            .await;
            let call = frame(&mut s).await;
            assert_eq!(call["method"], "turn/steer");
            assert_eq!(call["params"]["expectedTurnId"], TURN);
            assert_eq!(call["params"]["threadId"], ID);
            assert_eq!(call["params"]["input"][0]["text"], "second");
            // The wrong receipt is not confirmation.
            s.send(Message::text(
                json!({"id":call["id"],"result":{"turnId":ID}}).to_string(),
            ))
            .await
            .unwrap();
        });
        let mut writer = agent.desktop_writer(ID, local).await.unwrap().0.unwrap();
        let guard = agent.desktop_write_guard(ID);
        let delivery = control_guard::Delivery::default();
        delivery.set_operation("fixture-op");
        let denied = control_guard::scope(Arc::new(|| false), writer.submit("first", &guard, None));
        assert!(delivery.scope(denied).await.is_err());
        assert!(delivery.not_started() && !guard.is_unconfirmed());
        assert!(matches!(
            delivery.scope(writer.submit("second", &guard, None)).await,
            Err(Error::UnknownOutcome(_))
        ));
        assert!(!delivery.not_started());
        drop(guard);
        assert!(matches!(
            agent.desktop_write_guard(ID).admit(),
            Err(Error::Unconfirmed { .. })
        ));
        assert!(agent.release_unconfirmed(ID, "wrong").is_err());
        agent.release_unconfirmed(ID, "fixture-op").unwrap();
        assert!(agent.desktop_write_guard(ID).admit().is_ok());
        owner.await.unwrap();
    }

    #[tokio::test]
    async fn no_owner_or_unverified_peer_never_gets_a_prompt() {
        let (_dir, agent, listener) = fixture().await;
        assert_eq!(
            agent.desktop_writer(ID, |_| false).await.unwrap().1,
            Some(IpcIssue::Identity)
        );
        let (mut rejected, _) = listener.accept().await.unwrap();
        use tokio::io::AsyncReadExt;
        assert_eq!(rejected.read(&mut [0; 1]).await.unwrap(), 0);
        let owner = tokio::spawn(async move {
            let mut s = join(listener).await;
            respond(
                &mut s,
                "thread/read",
                json!({"thread":{"id":ID,"status":{"type":"notLoaded"}}}),
            )
            .await;
            assert!(!matches!(s.next().await, Some(Ok(Message::Text(_)))));
        });
        assert_eq!(
            agent.desktop_writer(ID, local).await.unwrap().1,
            Some(IpcIssue::NotLoaded)
        );
        owner.await.unwrap();
    }
}
