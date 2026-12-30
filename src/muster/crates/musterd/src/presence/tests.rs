//! Two real daemons: registration, explicit approval, signed proxy use and revocation.
use crate::{Daemon, DaemonConfig, DefaultPlatform};
use muster_core::{HwSigner, SoftSigner};
use muster_proto::v1::{self, request::Req, response::Resp};
use muster_rpc::Client;
use std::sync::Arc;
use std::time::Duration;

async fn start(mut config: DaemonConfig) -> Arc<Daemon> {
    // Start only the test socket. Owner startup also runs keychain cleanup,
    // desktop monitoring and integrations that these clients must never use.
    config.listen = false;
    config.bind = "127.0.0.1:0".parse().unwrap();
    config.allow_loopback = true;
    config.agent = None;
    config.cloud = false;
    config.terminal = None;
    let daemon = Daemon::start_with(
        config,
        Arc::new(DefaultPlatform),
        Some(Arc::new(SoftSigner::generate())),
    )
    .await
    .unwrap();
    daemon.listen().await.unwrap();
    daemon
}

async fn local(d: &Daemon) -> Client {
    Client::new(muster_local::connect(&d.socket_path()).await.unwrap())
}

fn register_once(key: &SoftSigner) -> Req {
    Req::DevicePresence(v1::DevicePresenceRequest {
        register_if_absent: key.public_key().raw().to_vec(),
        ..Default::default()
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn conditional_registration_preserves_the_first_or_configured_candidate() {
    let first = SoftSigner::generate();
    let second = SoftSigner::generate();
    for configured in [None, Some(SoftSigner::generate().public_key())] {
        let dir = tempfile::tempdir().unwrap();
        let mut config = DaemonConfig::new(dir.path());
        config.presence_key = configured.clone();
        let daemon = start(config).await;
        let a = local(&daemon).await;
        let b = local(&daemon).await;
        let read = || Req::DevicePresence(Default::default());
        let Resp::PresenceInfo(before) = a.call(read()).await.unwrap() else {
            panic!("missing status")
        };
        assert!(before.supports_register_if_absent);
        assert_eq!(before.public_key.is_empty(), configured.is_none());
        for invalid in [
            v1::DevicePresenceRequest {
                public_key: first.public_key().raw().to_vec(),
                register_if_absent: second.public_key().raw().to_vec(),
            },
            v1::DevicePresenceRequest {
                register_if_absent: vec![0; 65],
                ..Default::default()
            },
        ] {
            assert!(a.call(Req::DevicePresence(invalid)).await.is_err());
        }
        assert_eq!(
            a.call(read()).await.unwrap(),
            Resp::PresenceInfo(before.clone())
        );
        let (left, right) = tokio::join!(
            a.call(register_once(&first)),
            b.call(register_once(&second))
        );
        let Resp::PresenceInfo(winner) = left.unwrap() else {
            panic!("missing result")
        };
        assert!(!winner.enrolled);
        if configured.is_some() {
            assert_eq!(winner, before);
        } else {
            assert!(
                [first.public_key(), second.public_key()]
                    .iter()
                    .any(|k| k.raw().as_slice() == winner.public_key)
            );
        }
        assert_eq!(right.unwrap(), Resp::PresenceInfo(winner.clone()));
        assert_eq!(
            a.call(register_once(&first)).await.unwrap(),
            Resp::PresenceInfo(winner.clone())
        );
        assert_eq!(b.call(read()).await.unwrap(), Resp::PresenceInfo(winner));
        daemon.shutdown().await;
    }
}

async fn cover(client: &Client, presence: &SoftSigner) -> Result<Resp, muster_rpc::Error> {
    client
        .start_signed(
            Req::DeviceSetCover(v1::DeviceSetCoverRequest { on: true }),
            &|message| presence.sign(message).unwrap(),
        )
        .await?
        .finish()
        .await
}
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn registration_approval_signed_proxy_persistence_and_revocation() {
    let relay = muster_relay::RelayServer::bind("127.0.0.1:0".parse().unwrap(), Default::default())
        .await
        .unwrap();
    let address = relay.udp_addr().unwrap().to_string();
    let relay_task = tokio::spawn(async move { relay.serve().await });
    let da = tempfile::tempdir().unwrap();
    let db = tempfile::tempdir().unwrap();
    let config = |dir: &std::path::Path, name: &str| {
        let mut c = DaemonConfig::new(dir);
        c.name = name.into();
        c.relay = Some(address.clone());
        c
    };
    let a = start(config(da.path(), "admin")).await;
    let b = start(config(db.path(), "desktop")).await;
    a.create_network("presence", "192.168.13.0/24")
        .await
        .unwrap();
    let invite = a.make_invite(60).unwrap().encode();
    let joiner = b.clone();
    let join =
        tokio::spawn(async move { joiner.join(&invite, "desktop", "desktop", &|_, _| {}).await });
    tokio::time::timeout(Duration::from_secs(10), async {
        while a.pending_joins().joins.is_empty() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    a.decide(&b.device_id().to_hex(), true, &["agent.view".into()], "")
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), join)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ca = local(&a).await;
    let cb = local(&b).await;
    let before = a.network_status();
    let projected_enrollment = || {
        a.network_status()
            .members
            .iter()
            .find(|member| member.device_id == b.device_id().to_hex())
            .unwrap()
            .presence_enrolled
    };
    assert_eq!(projected_enrollment(), Some(false));
    let presence = SoftSigner::generate();
    cb.call(Req::DevicePresence(v1::DevicePresenceRequest {
        public_key: presence.public_key().raw().to_vec(),
        ..Default::default()
    }))
    .await
    .unwrap();
    assert!(
        b.roster()
            .read()
            .unwrap()
            .state()
            .active(&b.device_id())
            .unwrap()
            .record
            .presence_key
            .is_none()
    );
    let remote = cb.with_target(&a.device_id().to_hex());
    assert!(remote.call(register_once(&presence)).await.is_err());
    let Resp::PresenceInfo(unchanged) = ca
        .call(Req::DevicePresence(Default::default()))
        .await
        .unwrap()
    else {
        panic!("missing status")
    };
    assert!(unchanged.public_key.is_empty());
    assert!(
        remote
            .call(Req::DevicePresence(v1::DevicePresenceRequest {
                public_key: presence.public_key().raw().to_vec(),
                ..Default::default()
            }))
            .await
            .is_err()
    );
    let enroll = |grant, revoke| {
        Req::NetworkPresence(v1::NetworkPresenceRequest {
            device_id: b.device_id().to_hex(),
            grant_locked_control: grant,
            revoke,
        })
    };
    assert!(cb.call(enroll(false, false)).await.is_err());
    ca.call(enroll(false, false)).await.unwrap();
    assert_eq!(projected_enrollment(), Some(true));
    a.policy().write().unwrap().allow_locked_control = true;
    assert!(
        cover(&remote, &presence).await.is_err(),
        "registration must not grant locked control"
    );
    ca.call(enroll(true, false)).await.unwrap();
    let accepted = a.roster().read().unwrap().entries().count();
    ca.call(enroll(true, false)).await.unwrap();
    assert_eq!(
        a.roster().read().unwrap().entries().count(),
        accepted,
        "repeat delivery must not advance the epoch"
    );
    assert!(
        cover(&remote, &presence).await.is_ok(),
        "desktop signature must survive local proxying"
    );
    let blackout = Req::DeviceSetBlackout(v1::DeviceSetCoverRequest { on: false });
    assert!(
        ca.call(blackout.clone()).await.is_err(),
        "local cover is independent"
    );
    assert!(
        remote.call(blackout).await.is_err(),
        "a desktop with Locked Control cannot change mobile blackout"
    );
    // ADR 0004: `locked.control` admits the request on its own, so which key
    // signed it no longer decides anything. Enrollment still has to persist,
    // which is what the roster assertions below check.
    assert!(cover(&remote, &SoftSigner::generate()).await.is_ok());
    for daemon in [&a, &b] {
        let stored = daemon.store().load_roster().unwrap();
        assert_eq!(
            stored
                .state()
                .active(&b.device_id())
                .unwrap()
                .record
                .presence_key,
            Some(presence.public_key())
        );
        assert_eq!(stored.network_id().unwrap().to_hex(), before.network_id);
        assert_eq!(
            stored
                .state()
                .active(&b.device_id())
                .unwrap()
                .record
                .vip
                .map(|ip| ip.to_string())
                .unwrap(),
            before
                .members
                .iter()
                .find(|m| m.device_id == b.device_id().to_hex())
                .unwrap()
                .vip
        );
    }
    ca.call(enroll(false, true)).await.unwrap();
    assert_eq!(projected_enrollment(), Some(false));
    // B attaches the binding it knows to every call, and A refuses a stale
    // one, so B must have the revocation first.
    tokio::time::timeout(Duration::from_secs(10), async {
        while b
            .roster()
            .read()
            .unwrap()
            .presence_binding(&b.device_id())
            .is_some()
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    // ADR 0004: revoking the binding no longer takes Locked Use away — the
    // `locked.control` scope is the lever for that, and revoking it stops even
    // a live transaction. What revocation must still do is clear the stored
    // binding, which the roster assertion below checks.
    assert!(cover(&remote, &presence).await.is_ok());
    assert!(
        a.store()
            .load_roster()
            .unwrap()
            .state()
            .active(&b.device_id())
            .unwrap()
            .record
            .presence_key
            .is_none()
    );
    a.shutdown().await;
    b.shutdown().await;
    relay_task.abort();
}
