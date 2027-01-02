//! Private sockets, in-memory keys and a synthetic peer. No system credentials.
use super::*;
use muster_app_core::desktop_presence::{Problem, Status};
use muster_core::{HwSigner, SoftSigner};
use muster_rpc::{Stream, TargetFuture};
use std::sync::atomic::{AtomicUsize, Ordering};
use v1::{request::Req, response::Resp};

#[derive(Default)]
struct Pair {
    local: Fixture,
    info: Mutex<v1::PresenceInfo>,
    before_write: Mutex<Option<v1::PresenceInfo>>,
    writes: AtomicUsize,
    peer: Arc<Peer>,
}
struct Peer {
    signer: SoftSigner,
    calls: AtomicUsize,
}
impl Default for Peer {
    fn default() -> Self {
        Self {
            signer: SoftSigner::generate(),
            calls: AtomicUsize::default(),
        }
    }
}
impl Handler for Pair {
    fn call(&self, ctx: Context, req: Req, events: EventSink) -> HandlerFuture<'_> {
        Box::pin(async move {
            if let Req::DevicePresence(reg) = req {
                let mut info = self.info.lock().unwrap();
                assert!(reg.public_key.is_empty(), "never request replacement");
                if !reg.register_if_absent.is_empty() {
                    self.writes.fetch_add(1, Ordering::SeqCst);
                    if let Some(changed) = self.before_write.lock().unwrap().take() {
                        *info = changed;
                    }
                    if info.supports_register_if_absent && info.public_key.is_empty() {
                        info.public_key = reg.register_if_absent;
                    }
                }
                return Resp::PresenceInfo(info.clone());
            }
            match self.local.call(ctx, req, events).await {
                Resp::NetworkStatus(mut net) => {
                    net.members[1] = v1::MemberView {
                        device_id: "peer".into(),
                        kind: "desktop".into(),
                        name: "Workshop".into(),
                        connected: true,
                        ..Default::default()
                    };
                    Resp::NetworkStatus(net)
                }
                other => other,
            }
        })
    }
    fn open_target(&self, target: &str) -> TargetFuture<'_> {
        assert_eq!(target, "peer");
        Box::pin(async move {
            let (a, b) = tokio::io::duplex(65536);
            tokio::spawn(muster_rpc::serve(b, Principal::Local, self.peer.clone()));
            Ok(Box::new(a) as Box<dyn Stream>)
        })
    }
}
impl Handler for Peer {
    fn call(&self, ctx: Context, req: Req, _: EventSink) -> HandlerFuture<'_> {
        Box::pin(async move {
            match &req {
                Req::BrowserSetup(_) => Resp::BrowserStatus(v1::BrowserStatus {
                    connected: true,
                    installed: true,
                    ..Default::default()
                }),
                Req::BrowserCall(query) => {
                    assert_eq!(query.json, r#"{"op":"ping"}"#);
                    self.signer
                        .public_key()
                        .verify(&muster_proto::presence_message(ctx.id, &req), &ctx.presence)
                        .unwrap();
                    self.calls.fetch_add(1, Ordering::SeqCst);
                    Resp::OpResult(v1::OpResult {
                        result_id: "verified".into(),
                        ..Default::default()
                    })
                }
                _ => Resp::Ack(v1::Ack {}),
            }
        })
    }
}

#[test]
fn desktop_presence_forwards_only_the_matching_enrolled_signature_once() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("presence.sock");
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let listener = rt.block_on(async { tokio::net::UnixListener::bind(&path).unwrap() });
    let pair = Arc::new(Pair::default());
    let (client, rx) =
        Connection::connect(path, temp.path().join("viewer")).unwrap_or_else(|_| panic!("connect"));
    let (stream, _) = rt.block_on(listener.accept()).unwrap();
    rt.spawn(muster_rpc::serve(stream, Principal::Local, pair.clone()));
    wait_for(&client, &rx, |v| v.self_.is_some() && v.network.is_some());
    let service = client.core().desktop_presence().unwrap();
    let key = &pair.peer.signer;
    let other = SoftSigner::generate();
    assert_eq!(
        rt.block_on(service.status()),
        Ok(Status::MissingOnOlderDaemon)
    );
    assert_eq!(
        rt.block_on(service.check_registration()),
        Err(Problem::UpdateDaemon)
    );
    assert_eq!(
        rt.block_on(service.register(key.public_key().raw().to_vec())),
        Err(Problem::UpdateDaemon)
    );
    pair.info.lock().unwrap().supports_register_if_absent = true;
    assert_eq!(rt.block_on(service.status()), Ok(Status::Missing));
    assert_eq!(rt.block_on(service.check_registration()), Ok(()));
    assert_eq!(pair.writes.load(Ordering::SeqCst), 0);
    assert_eq!(
        rt.block_on(service.register(vec![0; 65])),
        Err(Problem::Invalid)
    );
    assert!(matches!(
        rt.block_on(service.register(key.public_key().raw().to_vec())),
        Ok(Status::Registered(_))
    ));
    assert_eq!(
        rt.block_on(service.register(other.public_key().raw().to_vec())),
        Err(Problem::Changed)
    );
    assert_eq!(pair.writes.load(Ordering::SeqCst), 1);
    assert_eq!(
        rt.block_on(service.check_registration()),
        Err(Problem::Changed)
    );
    // Reading and signing with a previously registered key also work on older daemons.
    pair.info.lock().unwrap().supports_register_if_absent = false;
    client.core().intent(app::Intent {
        it: Some(It::OpenBrowser(app::OpenBrowser {
            device: "peer".into(),
            ..Default::default()
        })),
    });
    wait_for(&client, &rx, |v| {
        v.browser
            .as_ref()
            .is_some_and(|b| b.device == "peer" && !b.busy)
    });
    client.core().intent(app::Intent {
        it: Some(It::BrowserRun(app::BrowserRun {
            json: r#"{"op":"ping"}"#.into(),
        })),
    });
    let end = Instant::now() + Duration::from_secs(5);
    let (id, auth) = loop {
        assert!(Instant::now() < end, "no authentication request");
        match rx.try_recv() {
            Ok(Event::Effect(id, e)) => match e.ef {
                Some(app::effect::Ef::Authenticate(auth)) => break (id, auth),
                _ => client.answer(id, Some("unsupported")),
            },
            Ok(Event::View) => {
                client.take_view();
            }
            _ => std::thread::sleep(Duration::from_millis(5)),
        }
    };
    assert!(matches!(
        rt.block_on(service.prepare(auth.clone())),
        Err(Problem::NotEnrolled)
    ));
    pair.info.lock().unwrap().enrolled = true;
    let prepare = || rt.block_on(service.prepare(auth.clone())).unwrap();
    let wrong = other.sign(&auth.message).unwrap();
    let good = key.sign(&auth.message).unwrap();
    assert_eq!(
        rt.block_on(service.finish(prepare(), wrong)),
        Err(Problem::Invalid)
    );
    let stale = prepare();
    pair.info.lock().unwrap().enrolled = false;
    assert_eq!(
        rt.block_on(service.finish(stale, good.clone())),
        Err(Problem::Changed)
    );
    assert_eq!(pair.peer.calls.load(Ordering::SeqCst), 0);
    pair.info.lock().unwrap().enrolled = true;
    let data = rt.block_on(service.finish(prepare(), good)).unwrap();
    for effect in [id + 500, id, id] {
        client.core().effect_result(
            effect,
            app::EffectResult {
                ok: true,
                data: data.clone(),
                ..Default::default()
            },
        );
    }
    wait_for(&client, &rx, |v| {
        v.browser
            .as_ref()
            .is_some_and(|b| !b.busy && b.result == "verified")
    });
    assert_eq!(pair.peer.calls.load(Ordering::SeqCst), 1);
    assert_eq!(pair.writes.load(Ordering::SeqCst), 1);

    // A different writer or an older daemon can appear after the last read.
    for (observed, expected) in [
        (v1::PresenceInfo::default(), Problem::UpdateDaemon),
        (
            v1::PresenceInfo {
                supports_register_if_absent: true,
                public_key: other.public_key().raw().to_vec(),
                ..Default::default()
            },
            Problem::Changed,
        ),
    ] {
        *pair.info.lock().unwrap() = v1::PresenceInfo {
            supports_register_if_absent: true,
            ..Default::default()
        };
        *pair.before_write.lock().unwrap() = Some(observed.clone());
        let attempts = pair.writes.load(Ordering::SeqCst);
        assert_eq!(
            rt.block_on(service.register(key.public_key().raw().to_vec())),
            Err(expected)
        );
        assert_eq!(*pair.info.lock().unwrap(), observed);
        assert_eq!(pair.writes.load(Ordering::SeqCst), attempts + 1);
    }
}

#[test]
#[ignore = "Read only the installed candidate and enrollment. No registration, signing or key lookup."]
fn installed_desktop_presence_status_without_writes() {
    let (client, _) = Connection::open().unwrap_or_else(|_| panic!("desktop IPC unavailable"));
    let service = client.core().desktop_presence().unwrap();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let status = rt
        .block_on(service.status())
        .expect("read local Presence status");
    println!(
        "Local Presence candidate: {}",
        match status {
            Status::Missing | Status::MissingOnOlderDaemon => "none",
            Status::Registered(_) => "registered",
            Status::Enrolled(_) => "enrolled",
        }
    );
}
