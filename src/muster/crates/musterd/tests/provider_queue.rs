//! Independent RPC clients and sessions must share the target provider queue.
use muster_agent::{
    controller::{Controller, ControllerEvent, ProcessIdentity, ProcessState},
    model::{ControllerKind, PendingInteraction, SessionState},
};
use muster_proto::v1::{self, request::Req, response::Resp};
use musterd::{Daemon, DaemonConfig};
use std::sync::{Arc, Mutex};
use std::time::Duration;

struct NativeWork {
    kind: ControllerKind,
    session: String,
    card: Arc<Mutex<Option<PendingInteraction>>>,
    events: tokio::sync::mpsc::UnboundedSender<String>,
    release: Mutex<Option<std::sync::mpsc::Receiver<()>>>,
}
#[async_trait::async_trait]
impl Controller for NativeWork {
    fn kind(&self) -> ControllerKind {
        self.kind
    }
    fn session_id(&self) -> String {
        self.session.clone()
    }
    fn state(&self) -> SessionState {
        SessionState::Idle
    }
    fn process_identity(&self) -> ProcessIdentity {
        ProcessIdentity { pid: 1, start: 1 }
    }
    fn process_state(&self) -> ProcessState {
        ProcessState::Running
    }
    fn pending(&self) -> Vec<PendingInteraction> {
        self.card.lock().unwrap().clone().into_iter().collect()
    }
    async fn refresh_interactions(&self) -> Result<(), muster_agent::Error> {
        tokio::task::yield_now().await;
        self.events.send("inspect:refresh".into()).unwrap();
        Ok(())
    }
    fn question_diagnostic(&self) -> Result<String, muster_agent::Error> {
        self.events.send("inspect:diagnostic".into()).unwrap();
        Ok("read-only".into())
    }
    async fn send(&self, text: &str) -> Result<(), muster_agent::Error> {
        let wait = self.release.lock().unwrap().take();
        let events = self.events.clone();
        let text = text.to_owned();
        muster_agent::control_guard::spawn_blocking(move || {
            events.send(format!("{text}:start")).unwrap();
            if let Some(wait) = wait {
                wait.recv_timeout(Duration::from_secs(10)).unwrap();
            }
            events.send(format!("{text}:finish")).unwrap();
        })
        .await
        .unwrap();
        Ok(())
    }
    async fn respond(&self, id: &str, option: &str, _: &str) -> Result<(), muster_agent::Error> {
        let card = self.card.lock().unwrap().take().unwrap();
        assert_eq!(card.session, self.session);
        assert_eq!(card.id, id);
        assert_eq!(option, "Deny");
        self.events.send("respond".into()).unwrap();
        Ok(())
    }
    async fn interrupt(&self) -> Result<(), muster_agent::Error> {
        unreachable!()
    }
    async fn stop(&self) {}
}

/// Whether a Windows host refused the request: it drives a desktop session's
/// prompts and question cards, no inspection and no approval (ADR 0005).
fn host_refused(result: &Result<Resp, muster_rpc::Error>) -> bool {
    matches!(
        result,
        Err(muster_rpc::Error::Remote { code: v1::error::Code::Unavailable, message, .. })
            if message.contains("take prompts and answers to question cards only")
    )
}

async fn independent_clients(cancel_first: bool, second_kind: ControllerKind) {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("codex");
    std::fs::create_dir_all(home.join("sessions")).unwrap();
    let sessions = [
        "01a0e659-2de9-7f63-b80b-3b53fc7754e0",
        "01a0e659-2de9-7f63-b80b-3b53fc7754e1",
    ];
    for (index, id) in sessions.iter().enumerate() {
        std::fs::write(
            home.join(format!("sessions/rollout-{index}.jsonl")),
            format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\"}}}}\n"),
        )
        .unwrap();
    }
    let mut config = DaemonConfig::new(dir.path().join("daemon"));
    config.bind = "127.0.0.1:0".parse().unwrap();
    config.agent = Some(muster_agent::AgentConfig {
        codex_home: Some(home),
        claude_home: None,
        claude_desktop: None,
        deepseek_home: None,
        orca: Default::default(),
        ..Default::default()
    });
    config.terminal = None;
    let daemon = Daemon::start_with(config, Arc::new(musterd::DefaultPlatform), None)
        .await
        .unwrap();
    let agent = daemon.agent().unwrap();
    agent.rescan().await;
    let (events, mut observed) = tokio::sync::mpsc::unbounded_channel();
    let (release, wait) = std::sync::mpsc::channel();
    let cards = [Arc::new(Mutex::new(None)), Arc::new(Mutex::new(None))];
    for ((session, wait), card) in sessions.iter().zip([Some(wait), None]).zip(&cards) {
        agent.attach_native(Arc::new(NativeWork {
            kind: if *session == sessions[0] {
                ControllerKind::NativeApp
            } else {
                second_kind
            },
            session: session.to_string(),
            card: card.clone(),
            events: events.clone(),
            release: Mutex::new(wait),
        }));
    }
    // A plugin send that loses its controller in the queue cannot call
    // a provider desktop controller that now owns the same session.
    assert!(matches!(
        agent.send_to_plugin(sessions[0], "stale").await,
        Err(muster_agent::Error::Conflict(_))
    ));
    assert!(observed.try_recv().is_err());
    let first =
        muster_rpc::Client::new(muster_local::connect(&daemon.socket_path()).await.unwrap());
    let second =
        muster_rpc::Client::new(muster_local::connect(&daemon.socket_path()).await.unwrap());
    let request = |index: usize| {
        Req::AgentSend(v1::AgentSendRequest {
            op_id: format!("client-{index}"),
            session: sessions[index].into(),
            text: index.to_string(),
            ..Default::default()
        })
    };
    let call = first.start(request(0)).await.unwrap();
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), observed.recv())
            .await
            .unwrap()
            .as_deref(),
        Some("0:start")
    );
    let first_response = if cancel_first {
        call.cancel().await;
        assert!(
            tokio::time::timeout(Duration::from_secs(4), call.finish())
                .await
                .unwrap()
                .is_err()
        );
        None
    } else {
        Some(call)
    };
    let next = second.start(request(1)).await.unwrap();
    let overtook = tokio::time::timeout(Duration::from_millis(150), observed.recv()).await;
    release.send(()).unwrap();
    assert!(
        overtook.is_err(),
        "another client entered before the first OS operation finished: {overtook:?}"
    );
    for expected in ["0:finish", "1:start", "1:finish"] {
        assert_eq!(
            tokio::time::timeout(Duration::from_secs(2), observed.recv())
                .await
                .unwrap()
                .as_deref(),
            Some(expected)
        );
    }
    if let Some(call) = first_response {
        assert!(
            matches!(call.finish().await.unwrap(), Resp::OpResult(r) if r.status == v1::op_result::Status::Applied as i32)
        );
    }
    assert!(
        matches!(next.finish().await.unwrap(), Resp::OpResult(r) if r.status == v1::op_result::Status::Applied as i32)
    );
    let inspected = second
        .call(Req::AgentInspect(v1::AgentInspectRequest {
            session: sessions[1].into(),
            op_id: "inspect-only".into(),
        }))
        .await;
    if cfg!(windows) {
        assert!(host_refused(&inspected), "{inspected:?}");
    } else {
        assert!(matches!(inspected.unwrap(), Resp::DebugText(r) if r.text == "read-only"));
        for expected in ["inspect:refresh", "inspect:diagnostic"] {
            assert_eq!(observed.recv().await.as_deref(), Some(expected));
        }
    }
    assert!(
        observed.try_recv().is_err(),
        "inspection must not send or respond"
    );
    // A successful native press retires its card before the RPC publishes
    // the result. Neither an unrelated session nor a retry may enter it.
    let mut updates = agent.subscribe();
    let card = PendingInteraction {
        id: "approval".into(),
        kind: "approval".into(),
        session: sessions[1].into(),
        options: vec!["Deny".into()],
        ..Default::default()
    };
    *cards[1].lock().unwrap() = Some(card.clone());
    agent
        .controller_events()
        .send((card.session.clone(), ControllerEvent::Interaction(card)))
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !matches!(
            updates.recv().await.unwrap(),
            muster_agent::Event::Interaction(_)
        ) {}
    })
    .await
    .unwrap();
    let respond = |session: &str, op: &str| {
        Req::AgentRespond(v1::AgentRespondRequest {
            session: session.into(),
            interaction: "approval".into(),
            option: "Deny".into(),
            op_id: op.into(),
            ..Default::default()
        })
    };
    assert!(second.call(respond(sessions[0], "wrong")).await.is_err());
    let session = if cancel_first { "" } else { sessions[1] };
    let result = second.call(respond(session, "decision")).await;
    if cfg!(windows) {
        assert!(host_refused(&result), "{result:?}");
        assert!(observed.try_recv().is_err());
        assert!(cards[1].lock().unwrap().is_some());
        daemon.shutdown().await;
        return;
    }
    let result = result.unwrap();
    assert!(
        matches!(result, Resp::OpResult(r) if r.status == v1::op_result::Status::Applied as i32)
    );
    assert_eq!(observed.recv().await.as_deref(), Some("respond"));
    assert!(second.call(respond(session, "stale")).await.is_err());
    assert!(observed.try_recv().is_err());
    daemon.shutdown().await;
}

#[tokio::test]
async fn separate_clients_and_sessions_serialize_until_completion() {
    independent_clients(false, ControllerKind::NativeApp).await;
}

#[tokio::test]
async fn cancelled_rpc_does_not_release_provider_while_os_work_runs() {
    independent_clients(true, ControllerKind::NativeApp).await;
}

#[tokio::test]
async fn plugin_prompts_still_wait_for_the_catalog_provider_queue() {
    independent_clients(false, ControllerKind::Plugin).await;
}
