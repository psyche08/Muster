//! Join an already loaded desktop writer, without resuming or subscribing.
//! A connection is consumed by a single ledgered send (ADR 0476).
use crate::{
    AgentService, Error, control_guard,
    unconfirmed::{Origin, WriteGuard},
    viewer::is_uuid,
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use std::{
    os::unix::fs::{FileTypeExt, MetadataExt},
    path::Path,
    sync::Arc,
    time::Duration,
};
use tokio::{net::UnixStream, time::timeout};
use tokio_tungstenite::{WebSocketStream, client_async, tungstenite::Message};

/// Bind the local stdio relay to its own child before forwarding any bytes.
pub fn is_child(stream: &std::os::unix::net::UnixStream, pid: u32) -> bool {
    crate::deepseek_app::peer_pid(stream) == Some(pid)
}

type Socket = WebSocketStream<UnixStream>;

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

    fn desktop_codex(&self, id: &str) -> bool {
        let candidate = is_uuid(id)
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
    ) -> Result<Option<DesktopWriter>, Error> {
        if !self.desktop_codex(id) {
            return Ok(None);
        }
        let Some(home) = &self.config.codex_home else {
            return Ok(None);
        };
        let private = home.join("muster-desktop/owner.sock");
        let path = if tokio::fs::try_exists(&private).await.unwrap_or(false) {
            private
        } else {
            home.join("app-server-control/app-server-control.sock")
        };
        // Missing daemon or a different runtime: no write has been attempted.
        let Ok(Some((mut rpc, thread))) = timeout(Duration::from_secs(2), async {
            let mut rpc = Rpc::open(&path, verify).await?;
            let thread = rpc.read(id).await?;
            Some((rpc, thread))
        })
        .await
        else {
            return Ok(None);
        };
        if thread["status"]["type"] == "notLoaded" {
            return Ok(None);
        }
        let target = timeout(Duration::from_secs(2), rpc.target(id, &thread))
            .await
            .ok()
            .flatten()
            .ok_or_else(changed)?;
        Ok(Some(DesktopWriter {
            rpc,
            session: id.to_owned(),
            target,
        }))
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

struct Rpc {
    socket: Socket,
    next: u64,
}

impl Rpc {
    async fn open(path: &Path, verify: fn(u32) -> bool) -> Option<Self> {
        // The managed daemon publishes a symlink to a private socket.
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
        if !tokio::task::spawn_blocking(move || verify(pid))
            .await
            .ok()?
        {
            return None;
        }
        let stream = UnixStream::from_std(stream).ok()?;
        let (socket, _) = client_async("ws://localhost/rpc", stream).await.ok()?;
        let mut rpc = Self { socket, next: 0 };
        rpc.call(
            "initialize",
            json!({"clientInfo":{"name":"muster","version":env!("CARGO_PKG_VERSION")}}),
        )
        .await?;
        rpc.socket
            .send(Message::text(json!({"method":"initialized"}).to_string()))
            .await
            .ok()?;
        Some(rpc)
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
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use tokio::net::UnixListener;
    use tokio_tungstenite::accept_async;

    const ID: &str = "00000000-1234-4567-89ab-000000000001";
    const TURN: &str = "00000000-1234-4567-89ab-000000000002";

    fn thread() -> Value {
        json!({"id":ID,"originator":"Codex Desktop","source":"vscode",
            "status":{"type":"idle"},"canAcceptDirectInput":true,"ephemeral":false})
    }

    async fn frame(ws: &mut Socket) -> Value {
        let msg = ws.next().await.unwrap().unwrap();
        serde_json::from_str(msg.to_text().unwrap()).unwrap()
    }

    async fn respond(ws: &mut Socket, method: &str, result: Value) -> Value {
        let call = frame(ws).await;
        assert_eq!(call["method"], method);
        let reply = json!({"id":call["id"],"result":result});
        ws.send(Message::text(reply.to_string())).await.unwrap();
        call["params"].clone()
    }

    async fn fixture() -> (tempfile::TempDir, Arc<AgentService>, UnixListener) {
        let home = tempfile::Builder::new()
            .prefix("owner")
            .tempdir_in("/tmp")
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

    async fn join(listener: UnixListener) -> Socket {
        let (stream, _) = listener.accept().await.unwrap();
        let mut s = accept_async(stream).await.unwrap();
        respond(&mut s, "initialize", json!({})).await;
        assert_eq!(frame(&mut s).await["method"], "initialized");
        s
    }

    fn local(pid: u32) -> bool {
        pid == std::process::id()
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
        let writer = agent.desktop_writer(ID, local).await.unwrap().unwrap();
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
        let mut writer = agent.desktop_writer(ID, local).await.unwrap().unwrap();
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
        let mut writer = agent.desktop_writer(ID, local).await.unwrap().unwrap();
        let guard = agent.desktop_write_guard(ID);
        let delivery = control_guard::Delivery::default();
        delivery.set_operation("fixture-op".into());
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
        assert!(agent.desktop_writer(ID, |_| false).await.unwrap().is_none());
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
        assert!(agent.desktop_writer(ID, local).await.unwrap().is_none());
        owner.await.unwrap();
    }
}
