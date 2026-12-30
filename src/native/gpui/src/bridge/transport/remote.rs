use super::*;
use v1::{
    desktop_session_progress::Phase, desktop_session_request::Action, event::Ev, response::Resp,
};

pub(super) fn devices() -> [v1::MemberView; 2] {
    [
        ("host", "Design Studio", true),
        ("portable", "Field Laptop", false),
    ]
    .map(|(id, name, connected)| v1::MemberView {
        device_id: id.into(),
        name: name.into(),
        connected,
        kind: "desktop".into(),
        role: "member".into(),
        ..Default::default()
    })
}

#[derive(Default)]
pub(super) struct Service {
    confirm: tokio::sync::Notify,
    requests: Mutex<Vec<Action>>,
}

impl Service {
    pub(super) async fn handle(
        &self,
        request: v1::DesktopSessionRequest,
        events: EventSink,
    ) -> Resp {
        assert_eq!(request.device, "host");
        let action = request.action.unwrap();
        self.requests.lock().unwrap().push(action.clone());
        match action {
            Action::ViewVideo(_) | Action::ViewInWindow(_) | Action::ViewConfiguredWindow(_) => {
                events
                    .send(Ev::DesktopSession(v1::DesktopSessionProgress {
                        phase: Phase::Occupied as i32,
                        takeover: Some(v1::DesktopTakeoverPrompt {
                            confirmation: 41,
                            controller: "Studio Tablet".into(),
                        }),
                        ..Default::default()
                    }))
                    .await
                    .unwrap();
                let cancel = events.cancelled();
                tokio::select! {
                    _=cancel.cancelled()=>return Resp::Ack(v1::Ack{}),
                    _=self.confirm.notified()=>{}
                }
                events
                    .send(Ev::DesktopSession(v1::DesktopSessionProgress {
                        phase: Phase::Visible as i32,
                        ..Default::default()
                    }))
                    .await
                    .unwrap();
                cancel.cancelled().await;
            }
            Action::ConfirmTakeover(41) => self.confirm.notify_one(),
            _ => panic!("unexpected desktop action"),
        }
        Resp::Ack(v1::Ack {})
    }
}

fn open(client: &Connection, rx: &Receiver<Event>, device: &str) -> app::RemoteWorkspaceView {
    client.core().intent(app::Intent {
        it: Some(It::OpenRemote(app::SelectDevice {
            device_id: device.into(),
        })),
    });
    wait_for(client, rx, |v| {
        v.remote_workspace
            .as_ref()
            .is_some_and(|r| r.selected_device == device)
    })
    .remote_workspace
    .unwrap()
}

#[test]
#[ignore = "reads the installed desktop list without connecting to a host"]
fn installed_remote_projection_without_connecting() {
    let (client, rx) = Connection::open().unwrap_or_else(|_| panic!("desktop IPC unavailable"));
    wait_for(&client, &rx, |v| v.self_.is_some() && v.network.is_some());
    let v = open(&client, &rx, "");
    assert!(!v.session_open && v.settings.is_some());
    println!(
        "Projected {} paired desktops, {} online",
        v.devices.len(),
        v.devices.iter().filter(|d| d.connected).count()
    );
    if let Some(d) = v.devices.first() {
        let v = open(&client, &rx, &d.device_id);
        assert!(!v.session_open && v.native_session == 0 && v.takeover.is_none());
    }
}

#[test]
fn selecting_does_not_connect_and_only_the_current_takeover_is_sent() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("remote.sock");
    let listener = runtime.block_on(async { tokio::net::UnixListener::bind(&path).unwrap() });
    let (client, rx) =
        Connection::connect(path, temp.path().join("cache")).unwrap_or_else(|_| panic!("connect"));
    let (stream, _) = runtime.block_on(listener.accept()).unwrap();
    let server = Arc::new(Fixture {
        remote: Some(Service::default()),
        ..Default::default()
    });
    runtime.spawn(muster_rpc::serve(stream, Principal::Local, server.clone()));
    wait_for(&client, &rx, |v| v.self_.is_some() && v.network.is_some());
    let offline = open(&client, &rx, "portable");
    assert!(!offline.can_connect);
    let host = open(&client, &rx, "host");
    assert!(host.can_connect && !host.session_open);
    assert_eq!(host.devices.len(), 2);
    let service = server.remote.as_ref().unwrap();
    assert!(service.requests.lock().unwrap().is_empty());
    let send = |action| {
        client.core().intent(app::Intent {
            it: Some(It::DesktopSession(v1::DesktopSessionRequest {
                device: "host".into(),
                action: Some(action),
            })),
        })
    };
    send(Action::ViewInWindow(1));
    wait_for(&client, &rx, |v| {
        v.remote_workspace
            .as_ref()
            .and_then(|r| r.takeover.as_ref())
            .is_some_and(|p| p.confirmation == 41)
    });
    send(Action::ConfirmTakeover(40));
    send(Action::ConfirmTakeover(41));
    send(Action::ConfirmTakeover(41));
    wait_for(&client, &rx, |v| {
        v.remote_workspace
            .as_ref()
            .is_some_and(|r| r.session_open && r.takeover.is_none())
    });
    client.core().intent(app::Intent {
        it: Some(It::EndDesktopSession("host".into())),
    });
    wait_for(&client, &rx, |v| {
        v.remote_workspace.as_ref().is_some_and(|r| !r.session_open)
    });
    assert_eq!(
        *service.requests.lock().unwrap(),
        [Action::ViewInWindow(1), Action::ConfirmTakeover(41)]
    );
}
