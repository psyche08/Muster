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
    // Only the headless socket test grants input. A standalone fixture
    // window never captures keyboard input from the operator.
    control: bool,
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
                let video = matches!(action, Action::ViewVideo(_));
                if video {
                    let blue = include_bytes!(
                        "../../../../../../addons/remote-desktop/tests/blue-720p.h264"
                    );
                    events.send(Ev::DesktopVideo(blue.to_vec())).await.unwrap();
                }
                events
                    .send(Ev::DesktopSession(v1::DesktopSessionProgress {
                        phase: Phase::Visible as i32,
                        keyboard: video && self.control,
                        mouse: video && self.control,
                        ..Default::default()
                    }))
                    .await
                    .unwrap();
                cancel.cancelled().await;
            }
            Action::ConfirmTakeover(41) => self.confirm.notify_one(),
            Action::Keyboard(_) | Action::Pointer(_) => {}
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
    exercise(false);
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
#[test]
fn native_video_over_local_service_routes_input_only_after_takeover() {
    exercise(true);
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "CI runs a disposable copy with and without the compiled Linux engine"]
fn packaged_linux_daemon_checks_its_sibling_viewer() {
    use muster_core::SoftSigner;
    use musterd::{Daemon, DaemonConfig, DefaultPlatform};
    let expected = std::env::var("MUSTER_TEST_VIEWER_AVAILABLE")
        .unwrap()
        .parse::<bool>()
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let mut config = DaemonConfig::new(tmp.path());
        config.name = "Workshop".into();
        config.bind = "127.0.0.1:0".parse().unwrap();
        config.listen = false;
        config.cloud = false;
        config.agent = None;
        config.terminal = None;
        let daemon = Daemon::start_with(
            config,
            Arc::new(DefaultPlatform),
            Some(Arc::new(SoftSigner::generate())),
        )
        .await
        .unwrap();
        let state = daemon.device_state();
        assert!(!state.desktop_host_available);
        assert_eq!(state.desktop_viewer_available, expected);
        daemon.shutdown().await;
    });
}

fn exercise(video: bool) {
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
        remote: Some(Service {
            control: video,
            ..Default::default()
        }),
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
    send(if video {
        Action::ViewNative(1)
    } else {
        Action::ViewInWindow(1)
    });
    wait_for(&client, &rx, |v| {
        v.remote_workspace
            .as_ref()
            .and_then(|r| r.takeover.as_ref())
            .is_some_and(|p| p.confirmation == 41)
    });
    send(Action::ConfirmTakeover(40));
    send(Action::ConfirmTakeover(41));
    send(Action::ConfirmTakeover(41));
    let active = wait_for(&client, &rx, |v| {
        v.remote_workspace.as_ref().is_some_and(|r| {
            r.session_open && r.takeover.is_none() && (!video || (r.keyboard && r.mouse))
        })
    });
    let id = active.remote_workspace.unwrap().native_session;
    if video {
        assert_ne!(id, 0);
        #[cfg(target_os = "linux")]
        {
            assert!(client.take_frame(id + 1).is_none());
            assert_eq!(
                client.take_frame(id).unwrap().pixels.dimensions(),
                (1280, 720)
            );
        }
        let click = || {
            Action::Pointer(v1::DesktopPointer {
                x: 1234,
                y: 5678,
                kind: v1::desktop_pointer::Kind::Primary as i32,
                ..Default::default()
            })
        };
        client.core().desktop_input_sink("host".into(), id + 1)(click());
        let sink = client.core().desktop_input_sink("host".into(), id);
        sink(click());
        for down in [true, false] {
            sink(Action::Keyboard(v1::DesktopKeyboard {
                session: 0,
                input: Some(v1::desktop_keyboard::Input::Stroke(
                    v1::desktop_keyboard::Stroke {
                        code: 65,
                        down,
                        modifiers: 0,
                    },
                )),
            }));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while service.requests.lock().unwrap().len() < 5 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    client.core().intent(app::Intent {
        it: Some(It::EndDesktopSession("host".into())),
    });
    wait_for(&client, &rx, |v| {
        v.remote_workspace.as_ref().is_some_and(|r| !r.session_open)
    });
    let requests = service.requests.lock().unwrap();
    if video {
        assert_eq!(requests.len(), 5);
        assert!(
            matches!(&requests[0],Action::ViewVideo(v) if v.session==id && v.settings.is_some())
        );
        assert_eq!(requests[1], Action::ConfirmTakeover(41));
        assert!(
            matches!(&requests[2],Action::Pointer(p) if p.session==id && p.x==1234 && p.y==5678)
        );
        for (index, down) in [(3, true), (4, false)] {
            assert!(
                matches!(&requests[index],Action::Keyboard(k) if k.session==id &&
                matches!(&k.input,Some(v1::desktop_keyboard::Input::Stroke(s)) if s.code==65 && s.down==down))
            );
        }
        #[cfg(target_os = "linux")]
        assert!(client.take_frame(id).is_none());
    } else {
        assert_eq!(
            *requests,
            [Action::ViewInWindow(1), Action::ConfirmTakeover(41)]
        );
    }
}
