//! Real AppCore, IPC framing and cache, synthetic service. No external provider.
use super::*;
use app::intent::It;
use muster_proto::v1;
use muster_rpc::{Context, EventSink, Handler, HandlerFuture, Principal};
use std::time::{Duration, Instant};

#[derive(Default)]
struct Fixture(Mutex<Vec<(String, String)>>);

impl Handler for Fixture {
    fn call(&self, _: Context, req: v1::request::Req, events: EventSink) -> HandlerFuture<'_> {
        use v1::{request::Req, response::Resp};
        Box::pin(async move {
            match req {
                Req::DeviceInfo(_) => Resp::DeviceInfo(v1::DeviceInfo {
                    device_id: "local".into(),
                    name: "Studio".into(),
                    kind: "desktop".into(),
                    version: "0.1.0".into(),
                    platform: "macos".into(),
                    relay: "relay.example.org:9443".into(),
                    services: vec!["agent".into()],
                    state: Some(v1::DeviceState {
                        vip: "192.0.2.12".into(),
                        relay: "registered".into(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                Req::NetworkStatus(_) => Resp::NetworkStatus(v1::NetworkStatus {
                    has_network: true,
                    name: "Design Lab".into(),
                    vnet_cidr: "192.0.2.0/24".into(),
                    relay: "relay.example.org:9443".into(),
                    members: vec![v1::MemberView {
                        device_id: "local".into(),
                        name: "Studio".into(),
                        kind: "desktop".into(),
                        is_self: true,
                        fingerprint: "ABCD-1234".into(),
                        role: "admin".into(),
                        scopes: vec!["agents".into(), "agents:codex".into()],
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                Req::NetworkInvite(_) => Resp::InviteText(v1::InviteText {
                    text: "Muster synthetic invitation".into(),
                    expires_unix: std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap()
                        .as_secs()
                        + 300,
                }),
                Req::NetworkPending(_) => Resp::PendingJoins(Default::default()),
                Req::PolicyGet(_) => Resp::Policy(Default::default()),
                Req::Llm(_) => Resp::Llm(v1::LlmReply {
                    config: Some(Box::new(v1::LlmConfig {
                        gateways: vec![v1::LlmGateway {
                            id: "studio".into(),
                            name: "Studio".into(),
                            ..Default::default()
                        }],
                        ax_gateway: "studio".into(),
                        translation_gateway: "studio".into(),
                        ax_model: "Vision".into(),
                        translation_model: "Translate".into(),
                        asr_model: "Transcribe".into(),
                        tts_model: "Speech".into(),
                        revision: "sample".into(),
                        ..Default::default()
                    })),
                    ..Default::default()
                }),
                Req::AgentWatch(r) if r.catalog_only => {
                    let _ = events
                        .send(v1::event::Ev::AgentEvent(v1::AgentEvent {
                            ev: Some(v1::agent_event::Ev::ListChanged(v1::AgentSessionPage {
                                sessions: vec![v1::AgentSession {
                                    id: "example".into(),
                                    provider: "codex".into(),
                                    title: "Workshop".into(),
                                    state: "idle".into(),
                                    ..Default::default()
                                }],
                                ..Default::default()
                            })),
                        }))
                        .await;
                    events.cancelled().cancelled().await;
                    Resp::Ack(v1::Ack {})
                }
                Req::AgentWatch(r) if !r.session.is_empty() => {
                    let _ = events
                        .send(v1::event::Ev::AgentEvent(v1::AgentEvent {
                            ev: Some(v1::agent_event::Ev::State(v1::AgentSession {
                                id: r.session,
                                title: "Workshop".into(),
                                provider: "codex".into(),
                                state: "idle".into(),
                                ..Default::default()
                            })),
                        }))
                        .await;
                    events.cancelled().cancelled().await;
                    Resp::Ack(v1::Ack {})
                }
                Req::AgentMessages(r) => Resp::AgentMessages(v1::AgentMessagePage {
                    session: r.session,
                    messages: vec![v1::AgentMessage {
                        id: "reply".into(),
                        role: "assistant".into(),
                        kind: "text".into(),
                        text: "Sample transcript".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
                Req::AgentSend(r) => {
                    self.0.lock().unwrap().push((r.session.clone(), r.text));
                    Resp::OpResult(v1::OpResult {
                        status: v1::op_result::Status::Applied as i32,
                        result_id: r.session,
                        ..Default::default()
                    })
                }
                _ => Resp::Ack(v1::Ack {}),
            }
        })
    }
}

fn wait_for(
    client: &Connection,
    rx: &Receiver<Event>,
    test: impl Fn(&app::ViewModel) -> bool,
) -> Box<app::ViewModel> {
    let end = Instant::now() + Duration::from_secs(6);
    while Instant::now() < end {
        match rx.try_recv() {
            Ok(Event::View) => {
                let vm = client.take_view().unwrap();
                if test(&vm) {
                    return vm;
                }
            }
            Ok(Event::Effect(id, _)) => client.answer(id, Some("unavailable in fixture")),
            Ok(Event::Invalid) => panic!("invalid view"),
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    panic!("projection timeout")
}

#[test]
fn connect_send_receive_disconnect_and_reconnect_without_replay() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("fixture.sock");
    let cache = temp.path().join("viewer");
    let open = || Connection::connect(path.clone(), cache.clone());
    assert!(matches!(open(), Err(Fault::Daemon)));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let listener = runtime.block_on(async { tokio::net::UnixListener::bind(&path).unwrap() });
    let server = Arc::new(Fixture::default());
    let serve = || {
        let (stream, _) = runtime.block_on(listener.accept()).unwrap();
        // serve also owns a separate response writer. Stopping just the
        // reader future leaves that half open and does not simulate EOF.
        let handle = stream.into_std().unwrap();
        let stream = runtime.block_on(async {
            tokio::net::UnixStream::from_std(handle.try_clone().unwrap()).unwrap()
        });
        runtime.spawn(muster_rpc::serve(stream, Principal::Local, server.clone()));
        handle
    };
    let (client, rx) = open().unwrap_or_else(|_| panic!("initial connect"));
    let peer = serve();
    assert!(matches!(open(), Err(Fault::InUse)));
    wait_for(&client, &rx, |v| {
        v.self_.is_some() && v.screen() == app::Screen::Agents
    });
    client.core().intent(app::Intent {
        it: Some(It::OpenAgent(app::OpenAgent {
            session: "example".into(),
            ..Default::default()
        })),
    });
    let view = wait_for(&client, &rx, |v| {
        v.chat
            .as_ref()
            .is_some_and(|c| !c.loading && !c.timeline.is_empty() && c.draft.is_some())
    });
    let mut draft = view.chat.unwrap().draft.unwrap();
    draft.revision = "revision-1".into();
    draft.text = "fixture text".into();
    let send = app::AgentSend {
        text: draft.text.clone(),
        draft_id: "send-1".into(),
        ..Default::default()
    };
    client.core().intent(app::Intent {
        it: Some(It::ComposerAction(Box::new(app::ComposerAction {
            draft: Some(draft),
            action: Some(Box::new(app::Intent {
                it: Some(It::AgentSend(send)),
            })),
        }))),
    });
    wait_for(&client, &rx, |v| {
        v.chat
            .as_ref()
            .is_some_and(|c| !c.sending && c.sent_draft_id == "send-1")
    });
    peer.shutdown(std::net::Shutdown::Both).unwrap();
    let end = Instant::now() + Duration::from_secs(3);
    while !client.closed() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5))
    }
    assert!(client.closed());
    drop(client);
    let (client, rx) = open().unwrap_or_else(|_| panic!("reconnect"));
    let peer = serve();
    wait_for(&client, &rx, |v| {
        v.self_.is_some() && v.screen() == app::Screen::Agents
    });
    assert_eq!(
        *server.0.lock().unwrap(),
        [("example".into(), "fixture text".into())]
    );
    peer.shutdown(std::net::Shutdown::Both).unwrap();
}

/// Run the native window against synthetic data for visual inspection.
/// Only the child process inherits this temporary state directory.
#[test]
#[ignore = "launches the GPUI executable specified in MUSTER_GPUI_TEST_APP"]
fn isolated_window() {
    let executable = std::env::var_os("MUSTER_GPUI_TEST_APP").expect("path to the GPUI executable");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = muster_paths::socket_path(temp.path());
    let listener = runtime.block_on(async { tokio::net::UnixListener::bind(&path).unwrap() });
    let server = Arc::new(Fixture::default());
    let service = runtime.spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            tokio::spawn(muster_rpc::serve(stream, Principal::Local, server.clone()));
        }
    });
    let result = std::process::Command::new(executable)
        .env("MUSTER_DIR", temp.path())
        .status()
        .unwrap();
    service.abort();
    assert!(result.success());
}
