use super::*;
use app::{
    ReceiverAction as Action, ReceiverAudience, ReceiverService as Target, receiver_action::Kind,
};

pub(super) struct Service {
    pub policy: Mutex<v1::Policy>,
    writes: Mutex<Vec<v1::PolicySetRequest>>,
}

impl Default for Service {
    fn default() -> Self {
        Self {
            policy: Mutex::new(v1::Policy {
                offer_agent: true,
                offer_terminal: true,
                offer_network: Some(false),
                open_ports: vec!["tcp/443".into()],
                ax_allowlist: vec!["org.example.Editor".into()],
                service_grants: Some(v1::ServiceGrants::default()),
                ..Default::default()
            }),
            writes: Mutex::new(vec![]),
        }
    }
}

impl Service {
    pub fn save(&self, request: v1::PolicySetRequest) -> v1::Policy {
        let mut policy = self.policy.lock().unwrap();
        assert_eq!(request.expected.as_deref(), Some(&*policy));
        *policy = request.policy.clone().unwrap();
        self.writes.lock().unwrap().push(request);
        policy.clone()
    }
}

fn access(client: &Connection, rx: &Receiver<Event>) -> Box<app::ReceiverView> {
    wait_for(client, rx, |v| {
        v.self_.is_some() && v.network.is_some() && v.policy.is_some()
    });
    client.core().intent(app::Intent {
        it: Some(It::OpenSettings(app::OpenSettings {
            section: app::SettingsSection::Access as i32,
        })),
    });
    wait_for(client, rx, |v| {
        v.receiver.as_ref().is_some_and(|v| v.editable)
    })
    .receiver
    .unwrap()
}

#[test]
#[ignore = "Read installed local service settings without changing policy"]
fn installed_receiver_projection_without_writes() {
    let (client, rx) =
        Connection::open().unwrap_or_else(|_| panic!("installed viewer unavailable"));
    let v = access(&client, &rx);
    assert!(v.draft.is_none());
    assert!(v.services.iter().any(|r| r.service() == Target::Network));
    println!("Local access overview ready. Services {}", v.services.len());
}

#[test]
fn local_rules_require_review_fresh_policy_and_explicit_save() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("receiver.sock");
    let listener = runtime.block_on(async { tokio::net::UnixListener::bind(&path).unwrap() });
    let (client, rx) =
        Connection::connect(path, temp.path().join("cache")).unwrap_or_else(|_| panic!("connect"));
    let (stream, _) = runtime.block_on(listener.accept()).unwrap();
    let server = Arc::new(Fixture::default());
    runtime.spawn(muster_rpc::serve(stream, Principal::Local, server.clone()));
    let mut v = access(&client, &rx);
    let press = |rev, kind: Kind| {
        client.core().intent(app::Intent {
            it: Some(It::Receiver(Action {
                kind: kind as i32,
                revision: rev,
                service: Target::Terminals as i32,
                enabled: true,
                device_id: "phone".into(),
                audience: ReceiverAudience::Assigned as i32,
                scope: "terminal.view".into(),
            })),
        })
    };
    for conflict in [true, false] {
        for kind in [
            Kind::Begin,
            Kind::Audience,
            Kind::Add,
            Kind::Assign,
            Kind::Review,
        ] {
            press(v.revision, kind);
            v = wait_for(&client, &rx, |vm| {
                vm.receiver
                    .as_ref()
                    .is_some_and(|p| p.revision > v.revision)
            })
            .receiver
            .unwrap();
        }
        assert!(v.reviewing && v.changed);
        assert_eq!(v.rules[0].device_ids, ["phone"]);
        assert_eq!(v.members.len(), 1);
        assert!(server.receiver.writes.lock().unwrap().is_empty());
        if conflict {
            server.receiver.policy.lock().unwrap().offer_tasks = true;
        }
        press(v.revision, Kind::Save);
        v = wait_for(&client, &rx, |vm| {
            vm.receiver.as_ref().is_some_and(|p| {
                p.editable
                    && p.draft.is_none()
                    && p.services
                        .iter()
                        .any(|r| r.service() == Target::Tasks && r.offered == Some(true))
                    && (conflict
                        || p.services.iter().any(|r| {
                            r.service() == Target::Terminals
                                && r.audience() == ReceiverAudience::Assigned
                        }))
            })
        })
        .receiver
        .unwrap();
        assert_eq!(
            server.receiver.writes.lock().unwrap().len(),
            usize::from(!conflict)
        );
    }
    let writes = server.receiver.writes.lock().unwrap();
    let mut expected = *writes[0].expected.clone().unwrap();
    assert!(expected.offer_tasks);
    expected.service_grants.as_mut().unwrap().terminals = Some(v1::GrantSet {
        all_devices: false,
        rules: vec![v1::DeviceGrant {
            scope: "terminal.view".into(),
            device_ids: vec!["phone".into()],
            keyboard: false,
        }],
    });
    assert_eq!(writes[0].policy.as_ref(), Some(&expected));
}
