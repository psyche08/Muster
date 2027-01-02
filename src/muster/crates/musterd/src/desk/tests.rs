//! The local owner's desk requests (ADR 0017), on a daemon whose network
//! holds this Mac (Mac-A), two other Macs and a phone.

use std::sync::Arc;
use std::time::Duration;

use muster_core::roster::DeviceKind;
use muster_core::{Author, DeviceRecord, HwSigner, SoftSigner};
use muster_proto::v1::{request::Req, response::Resp};
use muster_rpc::{Client, Principal};

use super::store::Invite;
use super::*;

struct Fixture {
    _dir: tempfile::TempDir,
    daemon: Arc<Daemon>,
    mac_b: DeviceId,
    mac_c: DeviceId,
    phone: DeviceId,
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let mut config = crate::DaemonConfig::new(dir.path());
    config.listen = false;
    config.agent = None;
    config.cloud = false;
    config.bind = "127.0.0.1:0".parse().unwrap();
    let daemon = Daemon::start_with(
        config,
        Arc::new(crate::DefaultPlatform),
        Some(Arc::new(SoftSigner::generate())),
    )
    .await
    .unwrap();
    let record =
        |name: &str, kind| DeviceRecord::new(SoftSigner::generate().public_key(), name, kind);
    let members = [
        record("Mac-B", DeviceKind::Desktop),
        record("Mac-C", DeviceKind::Desktop),
        record("Phone", DeviceKind::Phone),
    ];
    {
        let mut roster = daemon.roster().write().unwrap();
        let genesis = Author {
            roster: &roster,
            signer: &**daemon.signer(),
        }
        .genesis(
            "test",
            ("192.168.14.0".parse().unwrap(), 24),
            daemon.own_record(),
        )
        .unwrap();
        roster.insert(genesis).unwrap();
        for member in &members {
            let add = Author {
                roster: &roster,
                signer: &**daemon.signer(),
            }
            .add(member.clone())
            .unwrap();
            roster.insert(add).unwrap();
        }
    }
    let [mac_b, mac_c, phone] = members.map(|m| m.device_id);
    Fixture {
        _dir: dir,
        daemon,
        mac_b,
        mac_c,
        phone,
    }
}

/// One entry as the owner's requests carry it and the view shows it: one
/// right, the share (ADR 0017).
fn entry(peer: DeviceId, share: bool) -> v1::DeskGrant {
    v1::DeskGrant {
        device_id: peer.to_hex(),
        share,
    }
}

fn desk(daemon: &Daemon) -> DeskPolicy {
    daemon.policy().read().unwrap().desk.clone()
}

fn client(daemon: &Arc<Daemon>, principal: Principal) -> Client {
    let (app, server) = tokio::io::duplex(65536);
    tokio::spawn(muster_rpc::serve(
        server,
        principal,
        Arc::new(crate::MusterHandler::new(Arc::downgrade(daemon))),
    ));
    Client::new(app)
}

fn request(op: Op) -> Req {
    Req::Desk(v1::DeskRequest { op: Some(op) })
}

async fn next(watch: &mut muster_rpc::Call) -> v1::DeskStatus {
    match tokio::time::timeout(Duration::from_secs(5), watch.events.recv())
        .await
        .expect("desk status in time")
        .expect("desk stream")
    {
        v1::event::Ev::Desk(status) => status,
        other => panic!("expected desk status, got {other:?}"),
    }
}

#[tokio::test]
async fn desk_requests_write_grants_and_bump_generation() {
    let f = fixture().await;
    let daemon = &f.daemon;
    assert_eq!(desk(daemon), DeskPolicy::default());
    let start = daemon.desk.generation();

    apply(daemon, Op::AddMember(entry(f.mac_b, true))).unwrap();
    let stored = desk(daemon).grants[&f.mac_b];
    assert!(stored.share);
    let pairing = DesktopPairing::current(
        daemon.roster().read().unwrap().state(),
        daemon.device_id(),
        f.mac_b,
    );
    assert_eq!(Some(stored.pairing), pairing);
    assert_eq!(daemon.desk.generation(), start + 1);
    // Persisted with the rest of the policy.
    assert_eq!(daemon.store().policy().unwrap().desk, desk(daemon));
    // Adding the same entry again writes nothing, so no lease is revoked.
    apply(daemon, Op::AddMember(entry(f.mac_b, true))).unwrap();
    assert_eq!(daemon.desk.generation(), start + 1);
    // Adding it unshared, as an older CLI's `--no-input` does, replaces the
    // entry as sent, never widened, and keeps its colour.
    apply(daemon, Op::AddMember(entry(f.mac_b, false))).unwrap();
    assert!(!desk(daemon).grants[&f.mac_b].share);
    assert_eq!(daemon.desk.generation(), start + 2);
    apply(daemon, Op::AddMember(entry(f.mac_c, true))).unwrap();
    let slots = DeskStore::new(daemon.store()).color_slots().unwrap();
    assert_eq!((slots[&f.mac_b], slots[&f.mac_c]), (0, 1));

    // A share change keeps the pairing; an unchanged one writes nothing.
    let before = daemon.desk.generation();
    apply(daemon, Op::SetRights(entry(f.mac_b, false))).unwrap();
    assert_eq!(daemon.desk.generation(), before);
    apply(daemon, Op::SetRights(entry(f.mac_b, true))).unwrap();
    assert_eq!(daemon.desk.generation(), before + 1);
    let stored = desk(daemon).grants[&f.mac_b];
    assert!(stored.share);
    assert_eq!(Some(stored.pairing), pairing);
    apply(daemon, Op::SetRights(entry(f.mac_b, false))).unwrap();
    assert!(!desk(daemon).grants[&f.mac_b].share);
    assert_eq!(daemon.desk.generation(), before + 2);
    let slots = DeskStore::new(daemon.store()).color_slots().unwrap();
    assert_eq!(slots[&f.mac_b], 0);

    // Removing frees the colour for the next Mac only.
    apply(daemon, Op::RemoveMember(f.mac_b.to_hex())).unwrap();
    assert!(!desk(daemon).grants.contains_key(&f.mac_b));
    assert_eq!(daemon.desk.generation(), before + 3);
    let slots = DeskStore::new(daemon.store()).color_slots().unwrap();
    assert!(!slots.contains_key(&f.mac_b));
    assert_eq!(slots[&f.mac_c], 1);
    apply(daemon, Op::RemoveMember(f.mac_b.to_hex())).unwrap();
    assert_eq!(daemon.desk.generation(), before + 3);
    assert!(matches!(
        apply(daemon, Op::SetRights(entry(f.mac_b, true))),
        Err(Error::NotFound(_))
    ));

    // Only another active desktop can be a member.
    let stranger = SoftSigner::generate().public_key().device_id();
    for (peer, refused) in [
        (f.phone, "phone"),
        (daemon.device_id(), "this Mac"),
        (stranger, "stranger"),
    ] {
        assert!(
            apply(daemon, Op::AddMember(entry(peer, true))).is_err(),
            "{refused}"
        );
    }
    let malformed = v1::DeskGrant {
        device_id: "not-a-device".into(),
        ..entry(f.mac_b, true)
    };
    assert!(matches!(
        apply(daemon, Op::AddMember(malformed)),
        Err(Error::Invalid(_))
    ));
    assert_eq!(desk(daemon).grants.keys().collect::<Vec<_>>(), [&f.mac_c]);
    daemon.shutdown().await;
}

/// `set_options.interface` (ADR 0017): checked before anything is written,
/// stored in its canonical form (`vnet` is `peerlink`, `auto` is stored as
/// nothing), shown in `DeskPolicy.interface`, and every write, even of the
/// same value, counts for the engine to forget what it learned, while only
/// a change bumps the lease generation.
#[tokio::test]
async fn interface_option_checked_and_stored() {
    let f = fixture().await;
    let daemon = &f.daemon;
    let options = |interface: &str| v1::DeskOptions {
        interface: Some(interface.into()),
        ..Default::default()
    };
    assert_eq!(status(daemon).unwrap().policy.unwrap().interface, "auto");
    let start = daemon.desk.generation();
    let writes = daemon.desk.interface_writes();
    for bad in ["Wifi", "bluetooth", "en0x", ""] {
        let refused = apply(daemon, Op::SetOptions(options(bad)));
        assert!(matches!(refused, Err(Error::Invalid(_))), "{bad:?}");
    }
    assert_eq!(daemon.desk.generation(), start);
    assert_eq!(daemon.desk.interface_writes(), writes);
    apply(daemon, Op::SetOptions(options("bridge0"))).unwrap();
    assert_eq!(desk(daemon).interface_choice(), "bridge0");
    assert_eq!(daemon.desk.generation(), start + 1);
    assert_eq!(daemon.desk.interface_writes(), writes + 1);

    apply(daemon, Op::SetOptions(options("vnet"))).unwrap();
    assert_eq!(desk(daemon).interface.as_deref(), Some("peerlink"));
    assert_eq!(daemon.store().policy().unwrap().desk, desk(daemon));
    assert_eq!(
        status(daemon).unwrap().policy.unwrap().interface,
        "peerlink"
    );
    assert_eq!(daemon.desk.generation(), start + 2);
    // The same value again writes nothing, and still forgets.
    apply(daemon, Op::SetOptions(options("peerlink"))).unwrap();
    assert_eq!(daemon.desk.generation(), start + 2);
    assert_eq!(daemon.desk.interface_writes(), writes + 3);
    // `auto` is the default and stored as nothing.
    apply(daemon, Op::SetOptions(options("auto"))).unwrap();
    assert!(desk(daemon).interface.is_none());
    assert_eq!(daemon.desk.interface_writes(), writes + 4);
    // An absent field keeps the interface and forgets nothing.
    apply(daemon, Op::SetOptions(options("thunderbolt"))).unwrap();
    apply(daemon, Op::SetOptions(v1::DeskOptions::default())).unwrap();
    assert_eq!(desk(daemon).interface_choice(), "thunderbolt");
    assert_eq!(daemon.desk.interface_writes(), writes + 5);
    daemon.shutdown().await;
}

/// Accepting grants the inviting Mac only, under its own rights; an invite
/// alone grants nothing, and declining drops it.
#[tokio::test]
async fn accept_invite_grants_the_inviting_mac_only() {
    let f = fixture().await;
    let daemon = &f.daemon;
    let received_unix_ms = now_ms();
    for (peer, id) in [(f.mac_b, 1), (f.mac_c, 2)] {
        invite(daemon, peer, id, received_unix_ms);
    }
    assert!(desk(daemon).grants.is_empty());
    assert_eq!(status(daemon).unwrap().invites.len(), 2);

    let start = daemon.desk.generation();
    apply(daemon, Op::AcceptInvite(entry(f.mac_b, true))).unwrap();
    let grants = desk(daemon).grants;
    assert_eq!(grants.keys().collect::<Vec<_>>(), [&f.mac_b]);
    assert!(grants[&f.mac_b].share);
    assert_eq!(daemon.desk.generation(), start + 1);
    let shown = status(daemon).unwrap();
    assert_eq!(
        shown
            .invites
            .iter()
            .map(|i| i.device_id.clone())
            .collect::<Vec<_>>(),
        [f.mac_c.to_hex()]
    );
    assert_eq!(shown.color_slots[&f.mac_b.to_hex()], 0);
    assert_eq!(
        shown.invites[0].expires_unix_ms,
        received_unix_ms + store::INVITE_TTL_MS
    );

    // No invite, nothing to accept.
    assert!(matches!(
        apply(daemon, Op::AcceptInvite(entry(f.mac_b, true))),
        Err(Error::NotFound(_))
    ));
    apply(daemon, Op::DeclineInvite(f.mac_c.to_hex())).unwrap();
    assert!(status(daemon).unwrap().invites.is_empty());
    assert!(!desk(daemon).grants.contains_key(&f.mac_c));
    assert_eq!(daemon.desk.generation(), start + 1);

    // A new invite from a member it already shares with answers the
    // invite and leaves the grant and its lease alone.
    invite(daemon, f.mac_b, 3, now_ms());
    apply(daemon, Op::AcceptInvite(entry(f.mac_b, true))).unwrap();
    assert!(status(daemon).unwrap().invites.is_empty());
    assert_eq!(daemon.desk.generation(), start + 1);
    daemon.shutdown().await;
}

fn invite(daemon: &Daemon, peer: DeviceId, id: u64, received_unix_ms: u64) {
    DeskStore::new(daemon.store())
        .put_invite(
            &daemon.desk.edit(),
            peer,
            Invite {
                id,
                received_unix_ms,
            },
        )
        .unwrap();
}

/// Desk writes from concurrent requests never lose each other's records:
/// each Mac keeps its own colour, and an answered invite stays answered.
#[tokio::test]
async fn concurrent_desk_writes_keep_every_record() {
    let f = fixture().await;
    let daemon = &f.daemon;
    for round in 0..20 {
        invite(daemon, f.mac_b, round, now_ms());
        invite(daemon, f.mac_c, round, now_ms());
        std::thread::scope(|threads| {
            let add = threads.spawn(|| apply(daemon, Op::AddMember(entry(f.mac_b, true))));
            let accept = threads.spawn(|| apply(daemon, Op::AcceptInvite(entry(f.mac_c, true))));
            let read = threads.spawn(|| status(daemon));
            add.join().unwrap().unwrap();
            accept.join().unwrap().unwrap();
            read.join().unwrap().unwrap();
        });
        let shown = status(daemon).unwrap();
        assert!(shown.invites.is_empty(), "round {round}");
        let mut slots: Vec<_> = shown.color_slots.values().copied().collect();
        slots.sort();
        assert_eq!(slots, [0, 1], "round {round}");
        assert_eq!(desk(daemon).grants.len(), 2);
        for peer in [f.mac_b, f.mac_c] {
            apply(daemon, Op::RemoveMember(peer.to_hex())).unwrap();
        }
    }
    daemon.shutdown().await;
}

/// The Access page saves the whole policy. Whatever its copy of the desk
/// says, the stored grants stay, and no visitor's lease is disturbed.
#[tokio::test]
async fn set_policy_preserves_desk() {
    let f = fixture().await;
    let daemon = &f.daemon;
    let local = client(daemon, Principal::Local);
    local
        .call(request(Op::AddMember(entry(f.mac_b, true))))
        .await
        .unwrap();
    let kept = desk(daemon);
    let generation = daemon.desk.generation();
    let Resp::Policy(mut saved) = local
        .call(Req::PolicyGet(v1::PolicyGetRequest {}))
        .await
        .unwrap()
    else {
        panic!("expected the policy");
    };
    assert_eq!(saved.desk, Some(Box::new(view(&kept, false))));

    saved.allow_locked_control = true;
    let mut dropped = saved.clone();
    dropped.desk = None;
    let mut forged = saved.clone();
    forged.desk = Some(Box::new(v1::DeskPolicy {
        enabled: true,
        grants: vec![entry(f.mac_c, true)],
        ..Default::default()
    }));
    for policy in [dropped, forged] {
        let Resp::Policy(answer) = local
            .call(Req::PolicySet(v1::PolicySetRequest {
                policy: Some(policy),
                expected: None,
            }))
            .await
            .unwrap()
        else {
            panic!("expected the policy");
        };
        assert_eq!(answer.desk, Some(Box::new(view(&kept, false))));
        assert_eq!(desk(daemon), kept);
        assert_eq!(daemon.store().policy().unwrap().desk, kept);
        assert_eq!(daemon.desk.generation(), generation);
    }
    // The rest of the save applied.
    assert!(daemon.policy().read().unwrap().allow_locked_control);
    daemon.shutdown().await;
}

#[tokio::test]
async fn desk_watch_streams_changes_and_ends_with_ack() {
    let f = fixture().await;
    let daemon = &f.daemon;
    let local = client(daemon, Principal::Local);
    let mut watch = local.start(request(Op::Watch(true))).await.unwrap();
    let first = next(&mut watch).await;
    assert!(first.policy.unwrap().grants.is_empty());
    let Resp::Desk(answer) = local
        .call(request(Op::AddMember(entry(f.mac_b, true))))
        .await
        .unwrap()
    else {
        panic!("expected desk status");
    };
    let pushed = next(&mut watch).await;
    assert_eq!(pushed, answer);
    assert_eq!(pushed.policy.unwrap().grants, [entry(f.mac_b, true)]);
    // Asked once, it answers once.
    let Resp::Desk(once) = local.call(request(Op::Watch(false))).await.unwrap() else {
        panic!("expected desk status");
    };
    assert_eq!(once, answer);
    watch.cancel().await;
    assert!(matches!(watch.finish().await, Ok(Resp::Ack(_))));
    daemon.shutdown().await;
}

/// An invite expiring changes the status with no write: the watch pushes
/// it without the invite.
#[tokio::test]
async fn desk_watch_pushes_when_an_invite_expires() {
    let f = fixture().await;
    let daemon = &f.daemon;
    // Received almost a day ago: it expires about a second from now.
    invite(daemon, f.mac_b, 1, now_ms() + 1_000 - store::INVITE_TTL_MS);
    let local = client(daemon, Principal::Local);
    let mut watch = local.start(request(Op::Watch(true))).await.unwrap();
    let first = next(&mut watch).await;
    assert_eq!(first.invites.len(), 1);
    let generation = daemon.desk.generation();
    let expired = next(&mut watch).await;
    assert!(expired.invites.is_empty());
    assert!(now_ms() >= first.invites[0].expires_unix_ms);
    assert_eq!(expired.policy, first.policy);
    assert_eq!(daemon.desk.generation(), generation);
    watch.cancel().await;
    assert!(matches!(watch.finish().await, Ok(Resp::Ack(_))));
    daemon.shutdown().await;
}

/// Another member cannot read or write this Mac's desk through
/// `DeskRequest`, its watch included.
#[tokio::test]
async fn desk_requests_refused_from_a_member() {
    let f = fixture().await;
    let daemon = &f.daemon;
    let remote = client(daemon, Principal::Remote(f.mac_b));
    for op in [
        Op::Watch(true),
        Op::Watch(false),
        Op::AddMember(entry(f.mac_b, true)),
        Op::SetRights(entry(f.mac_b, true)),
        Op::RemoveMember(f.mac_c.to_hex()),
        Op::AcceptInvite(entry(f.mac_b, true)),
        Op::DeclineInvite(f.mac_b.to_hex()),
        // Every S8 op is the local owner's too (ADR 0017).
        Op::SetEnabled(false),
        Op::Release(true),
        Op::Resume(true),
        Op::SetOptions(v1::DeskOptions {
            lock_source: None,
            follow_desk_locks: Some(false),
            allow_relay: Some(true),
            interface: Some("peerlink".into()),
        }),
        Op::ApplyLayout(v1::DeskLayoutApply::default()),
        // So is a placement (ADR 0017).
        Op::Place(v1::DeskPlace::default()),
        Op::ResetDiagnostics(true),
        // So is a permission prompt (ADR 0017).
        Op::RequestPermission(1),
        // And the one-time notice (ADR 0017).
        Op::DismissClipboardNotice(true),
    ] {
        assert!(
            matches!(
                remote.call(request(op.clone())).await,
                Err(muster_rpc::Error::Remote {
                    code: v1::error::Code::Unauthorized,
                    ..
                })
            ),
            "{op:?}"
        );
    }
    assert!(desk(daemon).grants.is_empty());
    daemon.shutdown().await;
}

/// The policy shows the desk to this Mac's owner only. Every other member
/// reads it as absent, in its device watch too; the view does not look at
/// roles, so a network admin's `PolicyGet` gets the same.
#[tokio::test]
async fn desk_policy_shown_to_the_local_owner_only() {
    let f = fixture().await;
    let daemon = &f.daemon;
    apply(daemon, Op::AddMember(entry(f.mac_c, true))).unwrap();
    let shown = Some(Box::new(view(&desk(daemon), false)));
    assert_eq!(daemon.policy_view_for(Principal::Local).desk, shown);
    let remote = daemon.policy_view_for(Principal::Remote(f.mac_b));
    assert_eq!(remote.desk, None);
    assert_eq!(
        v1::Policy {
            desk: None,
            ..daemon.policy_view()
        },
        remote
    );

    for (principal, expected) in [
        (Principal::Local, shown),
        (Principal::Remote(f.mac_b), None),
    ] {
        let mut watch = client(daemon, principal)
            .start(Req::DeviceWatch(v1::DeviceWatchRequest {}))
            .await
            .unwrap();
        let policy = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                match watch.events.recv().await.expect("device stream") {
                    v1::event::Ev::Policy(policy) => break policy,
                    _ => continue,
                }
            }
        })
        .await
        .expect("policy in time");
        assert_eq!(policy.desk, expected, "{principal:?}");
        watch.cancel().await;
        assert!(matches!(watch.finish().await, Ok(Resp::Ack(_))));
    }
    daemon.shutdown().await;
}

/// Each cover keeps the desk out on its own: the blackout counts as soon as
/// the owner asks for it. Locked Use's part is in `locked_use::tests`.
#[test]
fn any_cover_keeps_the_desk_out() {
    let idle = crate::locked_use::Owner::new(None);
    let (on, off) = (Blackout::fixed(true), Blackout::fixed(false));
    assert!(!covered_by(false, &idle, None));
    assert!(!covered_by(false, &idle, Some(&off)));
    assert!(covered_by(false, &idle, Some(&on)));
    assert!(covered_by(true, &idle, None));
    assert!(covered_by(true, &idle, Some(&off)));
}

#[tokio::test]
async fn target_names_this_mac_and_follows_the_cover() {
    let f = fixture().await;
    let daemon = &f.daemon;
    let unlocked = target(daemon, false);
    assert_eq!(unlocked.host, Some(daemon.device_id()));
    assert!(!unlocked.locked && !unlocked.covered && !unlocked.run_active);
    assert!(!unlocked.held);
    assert!(target(daemon, true).locked);
    daemon.set_cover(true);
    assert!(target(daemon, false).covered);
    daemon.set_cover(false);
    assert!(!target(daemon, false).covered);
    daemon.shutdown().await;
}

/// The wire's view of sharing (ADR 0017): on by default with no choice
/// stored; while Flowbar's Universal Control holds that default it reads
/// off with `stopped_reason` "flowbar"; the hold changes nothing for an
/// owner's choice, and a stored stop shows as stored.
#[test]
fn view_shows_the_default_and_flowbar_hold() {
    let unchosen = DeskPolicy::default();
    let shown = view(&unchosen, false);
    assert!(shown.enabled && shown.enabled_by_default && shown.stopped_reason.is_empty());
    let held = view(&unchosen, true);
    assert!(!held.enabled && held.enabled_by_default);
    assert_eq!(held.stopped_reason, flowbar::STOPPED_REASON);

    let mut on = DeskPolicy::default();
    on.choose(true);
    let shown = view(&on, true);
    assert!(shown.enabled && !shown.enabled_by_default && shown.stopped_reason.is_empty());
    let mut off = DeskPolicy::default();
    off.choose(false);
    let shown = view(&off, true);
    assert!(!shown.enabled && !shown.enabled_by_default && shown.stopped_reason.is_empty());

    let mut interrupted = DeskPolicy::default();
    interrupted.stop("interrupted");
    let shown = view(&interrupted, true);
    assert!(!shown.enabled && shown.enabled_by_default);
    assert_eq!(shown.stopped_reason, "interrupted");
}

/// The switch builds before archived ADR 0450 stored is read once at start: an off
/// with a Mac added stays the owner's off and is stored again in the new
/// form; a policy already in the new form is not written.
#[test]
fn stored_switch_read_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = muster_store::Store::open(&dir.path().join("musterd.db")).unwrap();
    let pairing = DesktopPairing {
        network: muster_core::roster::EntryHash([1; 32]),
        host: muster_core::roster::EntryHash([2; 32]),
        viewer: muster_core::roster::EntryHash([3; 32]),
    };
    let mut legacy = serde_json::to_value(LocalPolicy::default()).unwrap();
    legacy["desk"]["enabled"] = serde_json::json!(false);
    legacy["desk"]["grants"] = serde_json::to_value(std::collections::BTreeMap::from([(
        DeviceId([9; 32]),
        DeskGrant::new_entry(pairing),
    )]))
    .unwrap();
    store
        .set_meta("policy", &serde_json::to_vec(&legacy).unwrap())
        .unwrap();
    let policy = store.policy().unwrap();
    assert_eq!(policy.desk.sharing, Some(false));
    note_stored_policy(&store, &policy).unwrap();
    let raw: serde_json::Value =
        serde_json::from_slice(&store.meta("policy").unwrap().unwrap()).unwrap();
    assert_eq!(raw["desk"]["sharing"], serde_json::json!(false));
    assert!(raw["desk"].get("enabled").is_none(), "{raw}");
    assert_eq!(store.policy().unwrap(), policy);

    let pretty = serde_json::to_vec_pretty(&policy).unwrap();
    store.set_meta("policy", &pretty).unwrap();
    note_stored_policy(&store, &policy).unwrap();
    assert_eq!(store.meta("policy").unwrap().unwrap(), pretty);
}

/// The rights builds before archived ADR 0455 stored are read once at start: each
/// entry's share is its keyboard-and-mouse right, never widened;
/// `send_clipboard` is dropped; the one-time notice is set because the
/// clipboard now goes to and from a Mac it did not before; and the policy
/// is stored again in the new form, which the next start does not write.
#[test]
fn stored_rights_merged_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = muster_store::Store::open(&dir.path().join("musterd.db")).unwrap();
    let pairing = stored_pairing();
    let (mac_b, mac_c) = (DeviceId([8; 32]), DeviceId([9; 32]));
    let mut legacy = serde_json::to_value(LocalPolicy::default()).unwrap();
    legacy["desk"]["send_clipboard"] = serde_json::json!(false);
    legacy["desk"]["grants"] = serde_json::json!({
        mac_b.to_hex(): {"input": true, "clipboard": false, "displays": false, "pairing": pairing},
        mac_c.to_hex(): {"input": false, "clipboard": true, "displays": false, "pairing": pairing},
    });
    store
        .set_meta("policy", &serde_json::to_vec(&legacy).unwrap())
        .unwrap();
    let policy = store.policy().unwrap();
    assert!(policy.desk.grants[&mac_b].share);
    assert!(!policy.desk.grants[&mac_c].share);
    assert!(policy.desk.clipboard_notice);
    note_stored_policy(&store, &policy).unwrap();
    let raw: serde_json::Value =
        serde_json::from_slice(&store.meta("policy").unwrap().unwrap()).unwrap();
    let desk = &raw["desk"];
    assert!(desk.get("send_clipboard").is_none(), "{raw}");
    assert_eq!(desk["clipboard_notice"], serde_json::json!(true));
    for (peer, share) in [(mac_b, true), (mac_c, false)] {
        let grant = &desk["grants"][peer.to_hex()];
        for key in ["input", "clipboard", "displays"] {
            assert_eq!(grant[key], serde_json::json!(share), "{key}: {raw}");
        }
    }
    let again = store.policy().unwrap();
    assert_eq!(again, policy);

    let pretty = serde_json::to_vec_pretty(&again).unwrap();
    store.set_meta("policy", &pretty).unwrap();
    note_stored_policy(&store, &again).unwrap();
    assert_eq!(store.meta("policy").unwrap().unwrap(), pretty);
}

/// An older policy whose shared entries already sent and received the
/// clipboard starts nothing new: it is stored in the new form without the
/// notice. One that shares with no Mac sets none either.
#[test]
fn stored_rights_without_a_new_clipboard_set_no_notice() {
    let pairing = stored_pairing();
    let mac_b = DeviceId([8; 32]);
    for (send_clipboard, input, clipboard) in [(true, true, true), (false, false, false)] {
        let dir = tempfile::tempdir().unwrap();
        let store = muster_store::Store::open(&dir.path().join("musterd.db")).unwrap();
        let mut legacy = serde_json::to_value(LocalPolicy::default()).unwrap();
        legacy["desk"]["send_clipboard"] = serde_json::json!(send_clipboard);
        legacy["desk"]["grants"] = serde_json::json!({
            mac_b.to_hex(): {"input": input, "clipboard": clipboard, "displays": false, "pairing": pairing},
        });
        store
            .set_meta("policy", &serde_json::to_vec(&legacy).unwrap())
            .unwrap();
        let policy = store.policy().unwrap();
        assert!(!policy.desk.clipboard_notice, "{legacy}");
        note_stored_policy(&store, &policy).unwrap();
        let raw: serde_json::Value =
            serde_json::from_slice(&store.meta("policy").unwrap().unwrap()).unwrap();
        assert!(raw["desk"].get("send_clipboard").is_none(), "{raw}");
        assert!(raw["desk"].get("clipboard_notice").is_none(), "{raw}");
    }
}

/// The one-time notice (ADR 0017): shown to the local app while set,
/// cleared by `dismiss_clipboard_notice`, which writes only once; a
/// `false` asks nothing.
#[tokio::test]
async fn clipboard_notice_shown_until_dismissed() {
    let f = fixture().await;
    let daemon = &f.daemon;
    assert!(!view(&desk(daemon), false).clipboard_notice);
    {
        let mut policy = daemon.policy().write().unwrap();
        policy.desk.clipboard_notice = true;
        daemon.store().set_policy(&policy).unwrap();
    }
    assert!(view(&desk(daemon), false).clipboard_notice);
    let start = daemon.desk.generation();
    apply(daemon, Op::DismissClipboardNotice(false)).unwrap();
    assert!(desk(daemon).clipboard_notice);
    assert_eq!(daemon.desk.generation(), start);
    apply(daemon, Op::DismissClipboardNotice(true)).unwrap();
    assert!(!desk(daemon).clipboard_notice);
    assert!(!daemon.store().policy().unwrap().desk.clipboard_notice);
    assert_eq!(daemon.desk.generation(), start + 1);
    apply(daemon, Op::DismissClipboardNotice(true)).unwrap();
    assert_eq!(daemon.desk.generation(), start + 1);
    daemon.shutdown().await;
}

/// What 1.7.0-beta1 stored, as it wrote it (ADR 0017): sharing
/// off with a Mac added, `send_clipboard` off, and the Mac's keyboard and
/// mouse on with its clipboard and displays off. It reads as the owner's
/// off, the Mac shared and the one-time notice set, and is stored once in
/// the new form: no `enabled` or `send_clipboard`, the three rights equal.
#[test]
fn beta1_policy_read_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = muster_store::Store::open(&dir.path().join("musterd.db")).unwrap();
    let mac_b = DeviceId([8; 32]);
    let mut stored = serde_json::to_value(LocalPolicy::default()).unwrap();
    stored["desk"] = serde_json::json!({
        "enabled": false,
        "follow_desk_locks": false,
        "allow_relay": false,
        "send_clipboard": false,
        "grants": {
            mac_b.to_hex(): {
                "input": true,
                "clipboard": false,
                "displays": false,
                "pairing": stored_pairing(),
            },
        },
    });
    store
        .set_meta("policy", &serde_json::to_vec(&stored).unwrap())
        .unwrap();
    let policy = store.policy().unwrap();
    assert_eq!(policy.desk.sharing, Some(false));
    assert!(policy.desk.grants[&mac_b].share);
    assert!(policy.desk.clipboard_notice);
    note_stored_policy(&store, &policy).unwrap();
    let raw: serde_json::Value =
        serde_json::from_slice(&store.meta("policy").unwrap().unwrap()).unwrap();
    let desk = &raw["desk"];
    for gone in ["enabled", "send_clipboard"] {
        assert!(desk.get(gone).is_none(), "{gone}: {raw}");
    }
    assert_eq!(desk["sharing"], serde_json::json!(false));
    assert_eq!(desk["clipboard_notice"], serde_json::json!(true));
    let grant = &desk["grants"][mac_b.to_hex()];
    for key in ["input", "clipboard", "displays"] {
        assert_eq!(grant[key], serde_json::json!(true), "{key}: {raw}");
    }
    assert_eq!(store.policy().unwrap(), policy);
}

/// A policy in the new form but for an entry whose rights differ, with no
/// `send_clipboard` stored (as only a hand edit makes): the entry alone
/// marks it as older, so it is stored again with the three rights equal.
#[test]
fn split_entry_alone_read_once() {
    let dir = tempfile::tempdir().unwrap();
    let store = muster_store::Store::open(&dir.path().join("musterd.db")).unwrap();
    let mac_b = DeviceId([8; 32]);
    let mut stored = serde_json::to_value(LocalPolicy::default()).unwrap();
    let desk = stored["desk"].as_object_mut().unwrap();
    assert!(!desk.contains_key("send_clipboard") && !desk.contains_key("enabled"));
    desk.insert(
        "grants".into(),
        serde_json::json!({
            mac_b.to_hex(): {
                "input": true,
                "clipboard": true,
                "displays": false,
                "pairing": stored_pairing(),
            },
        }),
    );
    store
        .set_meta("policy", &serde_json::to_vec(&stored).unwrap())
        .unwrap();
    let policy = store.policy().unwrap();
    assert!(policy.desk.grants[&mac_b].share);
    note_stored_policy(&store, &policy).unwrap();
    let raw: serde_json::Value =
        serde_json::from_slice(&store.meta("policy").unwrap().unwrap()).unwrap();
    let grant = &raw["desk"]["grants"][mac_b.to_hex()];
    for key in ["input", "clipboard", "displays"] {
        assert_eq!(grant[key], serde_json::json!(true), "{key}: {raw}");
    }
    assert_eq!(store.policy().unwrap(), policy);
}

/// An older CLI's `DeskGrant` carries its clipboard and displays rights
/// as fields 3 and 4, now reserved: they are dropped when the request is
/// decoded, and field 2, its keyboard-and-mouse right, is the share
/// (ADR 0017). Its `DeskOptions` with only `send_clipboard` (field 3)
/// writes nothing and leaves the generation alone.
#[tokio::test]
async fn older_cli_rights_read_as_the_share() {
    use muster_proto::Message;
    // device_id "ab", input false, clipboard true, displays true.
    let bytes = [0x0a, 0x02, b'a', b'b', 0x10, 0x00, 0x18, 0x01, 0x20, 0x01];
    let grant = v1::DeskGrant::decode(&bytes[..]).unwrap();
    assert_eq!(grant, entry_with("ab", false));
    // input true alone.
    let bytes = [0x0a, 0x02, b'a', b'b', 0x10, 0x01];
    assert_eq!(
        v1::DeskGrant::decode(&bytes[..]).unwrap(),
        entry_with("ab", true)
    );
    // An older CLI's DeskOptions with send_clipboard (field 3) on changes
    // nothing but what else it carries.
    let bytes = [0x08, 0x01, 0x18, 0x01];
    assert_eq!(
        v1::DeskOptions::decode(&bytes[..]).unwrap(),
        v1::DeskOptions {
            follow_desk_locks: Some(true),
            ..v1::DeskOptions::default()
        }
    );

    // Applied: `options --send-clipboard on` alone changes nothing, and
    // `rights --input off --clipboard on` stores a Mac not shared.
    let f = fixture().await;
    let daemon = &f.daemon;
    apply(daemon, Op::AddMember(entry(f.mac_b, true))).unwrap();
    let (before, start) = (desk(daemon), daemon.desk.generation());
    let stored = daemon.store().meta("policy").unwrap();
    let send_clipboard_on = v1::DeskOptions::decode(&[0x18, 0x01][..]).unwrap();
    assert_eq!(send_clipboard_on, v1::DeskOptions::default());
    apply(daemon, Op::SetOptions(send_clipboard_on)).unwrap();
    assert_eq!(desk(daemon), before);
    assert_eq!(daemon.desk.generation(), start);
    assert_eq!(daemon.store().meta("policy").unwrap(), stored);
    let mut bytes = vec![0x0a, 64];
    bytes.extend(f.mac_b.to_hex().bytes());
    bytes.extend([0x10, 0x00, 0x18, 0x01, 0x20, 0x01]);
    let rights = v1::DeskGrant::decode(&bytes[..]).unwrap();
    apply(daemon, Op::SetRights(rights)).unwrap();
    assert!(!desk(daemon).grants[&f.mac_b].share);
    assert_eq!(daemon.desk.generation(), start + 1);
    daemon.shutdown().await;
}

fn entry_with(device_id: &str, share: bool) -> v1::DeskGrant {
    v1::DeskGrant {
        device_id: device_id.into(),
        share,
    }
}

/// A pairing as the policy stores it.
fn stored_pairing() -> serde_json::Value {
    serde_json::to_value(DesktopPairing {
        network: muster_core::roster::EntryHash([1; 32]),
        host: muster_core::roster::EntryHash([2; 32]),
        viewer: muster_core::roster::EntryHash([3; 32]),
    })
    .unwrap()
}

#[tokio::test]
async fn lock_source_must_be_shared_and_is_forgotten_on_revocation() {
    let f = fixture().await;
    let daemon = &f.daemon;
    let choose = |id: DeviceId| {
        Op::SetOptions(v1::DeskOptions {
            lock_source: Some(id.to_hex()),
            ..Default::default()
        })
    };
    assert!(apply(daemon, choose(f.phone)).is_err());
    assert!(apply(daemon, choose(f.mac_b)).is_err());
    apply(daemon, Op::AddMember(entry(f.mac_b, true))).unwrap();
    apply(daemon, choose(f.mac_b)).unwrap();
    assert_eq!(desk(daemon).lock_source, Some(f.mac_b));
    assert!(apply(daemon, choose(f.mac_c)).is_err());
    assert_eq!(desk(daemon).lock_source, Some(f.mac_b));
    apply(daemon, Op::SetRights(entry(f.mac_b, false))).unwrap();
    assert!(!desk(daemon).follow_desk_locks);
    assert_eq!(desk(daemon).lock_source, None);
    apply(daemon, choose(daemon.device_id())).unwrap();
    assert_eq!(desk(daemon).lock_source, Some(daemon.device_id()));
    daemon.shutdown().await;
}
