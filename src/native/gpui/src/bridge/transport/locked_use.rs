//! A synthetic socket desktop and paired target. Only the gate and the
//! forwarded RPC path run. No system authentication, cover or console call.
use super::*;
use muster_core::{
    Author, DeviceId, DeviceKind, DeviceRecord, HwSigner, LocalPolicy, Roster, Scope, SoftSigner,
    locked_use::{Challenge, Console, Gate, MAX_TTL, Observation, Screen},
};
use muster_rpc::{Stream, TargetFuture};
use v1::{request::Req, response::Resp};

pub(super) struct Pair {
    local: Fixture,
    host: Arc<Host>,
}

struct Host {
    device: DeviceId,
    viewer: DeviceId,
    roster: Roster,
    gate: Mutex<Gate>,
    active: Mutex<Option<Vec<u8>>>,
    operations: Mutex<Vec<&'static str>>,
}

impl Pair {
    pub(super) fn new() -> Self {
        let mac = SoftSigner::generate();
        let viewer = SoftSigner::generate();
        let mut roster = Roster::new();
        let host = DeviceRecord::new(mac.public_key(), "Workshop", DeviceKind::Desktop);
        let first = Author {
            roster: &roster,
            signer: &mac,
        }
        .genesis("Test lab", ("192.168.14.0".parse().unwrap(), 24), host)
        .unwrap();
        roster.insert(first).unwrap();
        let mut user = DeviceRecord::new(viewer.public_key(), "Studio", DeviceKind::Desktop);
        user.scopes.insert(Scope::LockedControl);
        let second = Author {
            roster: &roster,
            signer: &mac,
        }
        .add(user)
        .unwrap();
        roster.insert(second).unwrap();
        let device = mac.public_key().device_id();
        Self {
            local: Fixture::default(),
            host: Arc::new(Host {
                device,
                viewer: viewer.public_key().device_id(),
                roster,
                gate: Mutex::new(Gate::new(device).unwrap()),
                active: Default::default(),
                operations: Default::default(),
            }),
        }
    }
}

impl Handler for Pair {
    fn call(&self, ctx: Context, req: Req, events: EventSink) -> HandlerFuture<'_> {
        Box::pin(async move {
            let viewer = self.host.viewer.to_hex();
            match self.local.call(ctx, req, events).await {
                Resp::DeviceInfo(mut info) => {
                    info.device_id = viewer;
                    Resp::DeviceInfo(info)
                }
                Resp::NetworkStatus(mut network) => {
                    network.self_id = viewer.clone();
                    network.network_id = self.host.roster.network_id().unwrap().to_hex();
                    network.members[0].device_id = viewer;
                    network.members[1] = v1::MemberView {
                        device_id: self.host.device.to_hex(),
                        name: "Workshop".into(),
                        kind: "desktop".into(),
                        role: "member".into(),
                        connected: true,
                        fingerprint: "ABCD-5678".into(),
                        ..Default::default()
                    };
                    Resp::NetworkStatus(network)
                }
                response => response,
            }
        })
    }

    fn open_target(&self, target: &str) -> TargetFuture<'_> {
        assert_eq!(target, self.host.device.to_hex());
        Box::pin(async move {
            let (a, b) = tokio::io::duplex(65536);
            tokio::spawn(muster_rpc::serve(b, Principal::Local, self.host.clone()));
            Ok(Box::new(a) as Box<dyn Stream>)
        })
    }
}

impl Handler for Host {
    fn call(&self, _: Context, req: Req, _: EventSink) -> HandlerFuture<'_> {
        use v1::locked_use_operation::Operation;
        Box::pin(async move {
            let now = Instant::now();
            let observation = Observation {
                at: now,
                screen: Screen::Locked,
                console: Some(Console {
                    uid: 501,
                    audit_session: 1,
                }),
                input_generation: Some(1),
                cover_nonce: None,
                watchdog_nonce: None,
                connected: true,
            };
            let policy = LocalPolicy {
                allow_locked_control: true,
                ..Default::default()
            };
            let mut active = self.active.lock().unwrap();
            match req {
                Req::DeviceInfo(_) => Resp::DeviceInfo(v1::DeviceInfo {
                    device_id: self.device.to_hex(),
                    platform: "macos".into(),
                    kind: "desktop".into(),
                    name: "Workshop".into(),
                    services: vec!["locked.device.v1".into()],
                    state: Some(v1::DeviceState {
                        manual_locked_use_active: active.is_some(),
                        manual_locked_use_owner: if active.is_some() {
                            self.viewer.to_hex()
                        } else {
                            String::new()
                        },
                        manual_locked_use_nonce: active.clone().unwrap_or_default(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                Req::LockedUsePrepare(r) => {
                    let op = r.operation.unwrap();
                    let Some(Operation::Device(device)) = &op.operation else {
                        panic!("expected a manual lease")
                    };
                    let challenge = self
                        .gate
                        .lock()
                        .unwrap()
                        .issue_device(
                            self.roster.state(),
                            &policy,
                            self.viewer,
                            &device.op_id,
                            muster_proto::locked_use::digest(&op),
                            MAX_TTL,
                            now,
                            observation,
                        )
                        .unwrap();
                    self.operations.lock().unwrap().push("prepare");
                    Resp::LockedUseChallenge(v1::LockedUseChallenge {
                        challenge: challenge.encode(),
                    })
                }
                Req::LockedUseExecute(r) => {
                    assert!(r.signature.is_empty());
                    let challenge = Challenge::decode(&r.challenge).unwrap();
                    self.gate
                        .lock()
                        .unwrap()
                        .arm(
                            self.roster.state(),
                            &policy,
                            self.viewer,
                            &challenge,
                            &r.signature,
                            now,
                            observation,
                        )
                        .unwrap();
                    self.operations.lock().unwrap().push("execute");
                    *active = Some(challenge.nonce().to_vec());
                    Resp::OpResult(v1::OpResult {
                        status: v1::op_result::Status::Applied as i32,
                        ..Default::default()
                    })
                }
                Req::LockedUseCancel(r) => {
                    assert_eq!(*active, Some(r.nonce));
                    self.operations.lock().unwrap().push("end");
                    *active = None;
                    *self.gate.lock().unwrap() = Gate::new(self.device).unwrap();
                    Resp::Ack(v1::Ack {})
                }
                _ => Resp::Ack(v1::Ack {}),
            }
        })
    }
}

#[test]
#[ignore = "Read the installed daemon and a paired Mac. Never start a lease."]
fn installed_locked_use_offers_without_writes() {
    let (client, rx) = Connection::open().unwrap_or_else(|_| panic!("desktop IPC unavailable"));
    let vm = wait_for(&client, &rx, |v| {
        v.self_.is_some() && v.device_locked_use.iter().any(|row| row.enabled)
    });
    let network = vm.network.as_ref().unwrap();
    for control in &vm.device_locked_use {
        assert!(
            network
                .members
                .iter()
                .any(|m| !m.is_self && m.device_id == control.device_id)
        );
    }
    assert!(vm.device_blackout.is_empty());
    let marker = muster_paths::state_dir()
        .unwrap()
        .join("require-locked-use-auth");
    assert_eq!(
        vm.require_locked_use_auth,
        !matches!(
            std::fs::symlink_metadata(marker), Err(e) if e.kind() == std::io::ErrorKind::NotFound
        )
    );
    println!(
        "Desktop preference matched. Eligible paired controls in this snapshot: {}",
        vm.device_locked_use.iter().filter(|v| v.enabled).count()
    );
}

#[test]
fn shared_opt_in_and_one_manual_lease_over_a_forwarded_socket() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let tmp = tempfile::tempdir().unwrap();
    let socket = tmp.path().join("lease.sock");
    let listener = runtime.block_on(async { tokio::net::UnixListener::bind(&socket).unwrap() });
    let pair = Arc::new(Pair::new());
    let marker = tmp.path().join("require-locked-use-auth");
    std::fs::write(&marker, []).unwrap();
    let cache = tmp.path().join("gpui-desktop");
    let (client, rx) =
        Connection::connect(socket, cache.clone()).unwrap_or_else(|_| panic!("connect"));
    let (stream, _) = runtime.block_on(listener.accept()).unwrap();
    runtime.spawn(muster_rpc::serve(stream, Principal::Local, pair.clone()));
    let host = &pair.host;
    let ready = |vm: &app::ViewModel, expected| {
        vm.device_locked_use
            .iter()
            .any(|row| row.device_id == host.device.to_hex() && row.enabled && row.on == expected)
    };
    let vm = wait_for(&client, &rx, |vm| ready(vm, false));
    assert!(vm.require_locked_use_auth);
    let send = |it| client.core().intent(app::Intent { it: Some(it) });
    send(It::SetRequireLockedUseAuth(false));
    wait_for(&client, &rx, |vm| !vm.require_locked_use_auth);
    assert!(!marker.exists());
    // The sibling app switches verification on after GPUI drew its settings.
    std::fs::write(&marker, []).unwrap();
    let change = |on| {
        send(It::SetDeviceLockedUse(app::SetDeviceLockedUse {
            device_id: host.device.to_hex(),
            on,
        }))
    };
    change(true);
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(
            Instant::now() < deadline,
            "no prompt, operations {:?}",
            host.operations.lock().unwrap()
        );
        match rx.try_recv() {
            Ok(Event::Effect(id, effect))
                if matches!(effect.ef, Some(app::effect::Ef::LocalAuth(_))) =>
            {
                assert_eq!(*host.operations.lock().unwrap(), ["prepare"]);
                client.answer(id, None);
                break;
            }
            Ok(Event::View) => {
                client.take_view();
            }
            Ok(Event::Effect(id, _)) => client.answer(id, Some("unavailable in fixture")),
            _ => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    let vm = wait_for(&client, &rx, |vm| ready(vm, true));
    assert!(
        vm.require_locked_use_auth
            && marker.exists()
            && !cache.join("require-locked-use-auth").exists()
    );
    change(true); // A replay of the old "start" intent must be inert.
    change(false);
    wait_for(&client, &rx, |vm| ready(vm, false));
    assert_eq!(
        *host.operations.lock().unwrap(),
        ["prepare", "execute", "end"]
    );
}
