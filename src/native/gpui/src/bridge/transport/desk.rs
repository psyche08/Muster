//! Only this synthetic service accepts writes during desk tests. Its watch
//! publishes the revised topology independently from the write's reply.
use super::*;
use v1::{desk_request::Op, response::Resp};

pub(super) struct Service {
    status: tokio::sync::watch::Sender<v1::DeskStatus>,
    writes: Mutex<Vec<Op>>,
}

impl Default for Service {
    fn default() -> Self {
        let tile = |device: &str, display: &str, x: f64, width: f64, height: f64| {
            let local = v1::DeskRect {
                x: 0.,
                y: 0.,
                width,
                height,
            };
            v1::DeskTile {
                device_id: device.into(),
                uuid: format!("display-{device}"),
                name: display.into(),
                local: Some(local),
                frame: Some(v1::DeskRect { x, ..local }),
                built_in: device == "local",
            }
        };
        let status = v1::DeskStatus {
            policy: Some(v1::DeskPolicy {
                enabled: true,
                enabled_by_default: true,
                interface: "auto".into(),
                grants: vec![
                    v1::DeskGrant {
                        device_id: "Notebook".into(),
                        share: true,
                    },
                    v1::DeskGrant {
                        device_id: "Workshop".into(),
                        share: false,
                    },
                ],
                ..Default::default()
            }),
            mode: v1::DeskMode::Ready as i32,
            peers: vec![v1::DeskPeerStatus {
                device_id: "Notebook".into(),
                entry: true,
                linked_in: true,
                linked_out: true,
                availability: v1::DeskAvailability::Available as i32,
                path: v1::DeskPath::Direct as i32,
                rtt_us: 2_000,
                rights_for_you: Some(v1::DeskRights {
                    input: true,
                    clipboard: true,
                    displays: true,
                    relay: true,
                }),
                ..Default::default()
            }],
            color_slots: [("local".into(), 0), ("Notebook".into(), 1)]
                .into_iter()
                .collect(),
            doc: Some(v1::DeskDocSummary {
                layout: Some(v1::DeskStamp {
                    lamport: 7,
                    author: "local".into(),
                }),
                tiles: vec![
                    tile("local", "Retina", 0., 1512., 982.),
                    tile("Notebook", "Studio Display", 1512., 1920., 1080.),
                ],
                ..Default::default()
            }),
            permissions: Some(v1::DeskPermissions {
                accessibility: v1::DeskAccess::Granted as i32,
                input_monitoring: v1::DeskAccess::Granted as i32,
                listen_event: v1::DeskAccess::Granted as i32,
                post_event: v1::DeskAccess::Granted as i32,
                ..Default::default()
            }),
            ..Default::default()
        };
        Self {
            status: tokio::sync::watch::channel(status).0,
            writes: Default::default(),
        }
    }
}

impl Service {
    pub(super) async fn handle(&self, r: v1::DeskRequest, events: EventSink) -> Resp {
        match r.op {
            Some(Op::Watch(true)) => {
                let mut status = self.status.subscribe();
                loop {
                    let value = status.borrow_and_update().clone();
                    if events.send(v1::event::Ev::Desk(value)).await.is_err() {
                        break;
                    }
                    tokio::select! {
                        _=events.cancelled().cancelled()=>break,
                        v=status.changed()=>if v.is_err(){break},
                    }
                }
                return Resp::Ack(v1::Ack {});
            }
            Some(Op::Watch(false)) | None => {}
            Some(op) => {
                self.writes.lock().unwrap().push(op.clone());
                self.status.send_modify(|v| {
                    let policy = v.policy.as_mut().unwrap();
                    match op {
                        Op::SetEnabled(on) => policy.enabled = on,
                        Op::SetRights(g) => {
                            if let Some(member) = policy
                                .grants
                                .iter_mut()
                                .find(|m| m.device_id == g.device_id)
                            {
                                *member = g
                            }
                        }
                        Op::ApplyLayout(change) => {
                            let doc = v.doc.as_mut().unwrap();
                            for t in change.tiles {
                                if let Some(old) = doc
                                    .tiles
                                    .iter_mut()
                                    .find(|o| o.uuid == t.uuid && o.device_id == t.device_id)
                                {
                                    old.frame = t.frame;
                                }
                            }
                            doc.layout.as_mut().unwrap().lamport += 1;
                        }
                        _ => {}
                    }
                });
            }
        }
        Resp::Desk(self.status.borrow().clone())
    }
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "read the installed Mac's sharing watch, without sending any intent"]
fn installed_sharing_watch_without_writes() {
    let (client, rx) =
        Connection::open().unwrap_or_else(|_| panic!("installed viewer unavailable"));
    let vm = wait_for(&client, &rx, |vm| {
        vm.self_.is_some() && vm.desk.as_ref().is_some_and(|d| d.supported && !d.loading)
    });
    let desk = vm.desk.unwrap();
    println!(
        "Desk watch ready. Members {}, candidates {}, tiles {}, permission rows {}",
        desk.members.len(),
        desk.candidates.len(),
        desk.layout.as_ref().map_or(0, |l| l.tiles.len()),
        desk.permissions.len()
    );
    assert!(!desk.switch_label.is_empty());
    assert!(desk.members.iter().filter(|m| !m.share).all(|m| {
        m.share_action
            .as_ref()
            .is_none_or(|a| !a.enabled || a.confirm.is_some())
    }));
}

#[cfg(target_os = "macos")]
#[test]
fn desk_layout_stays_a_draft_until_apply_and_returns_on_the_watch() {
    use app::{DeskIntent, MenuAction, desk_intent::Op as D};
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("desk.sock");
    let listener = runtime.block_on(async { tokio::net::UnixListener::bind(&path).unwrap() });
    let (client, rx) =
        Connection::connect(path, temp.path().join("cache")).unwrap_or_else(|_| panic!("connect"));
    let (stream, _) = runtime.block_on(listener.accept()).unwrap();
    let server = Arc::new(Fixture::default());
    runtime.spawn(muster_rpc::serve(stream, Principal::Local, server.clone()));
    let dispatch = |it| client.core().intent(app::Intent { it: Some(it) });
    let press = |key: &str, button: &app::PanelAction| {
        assert!(button.enabled);
        dispatch(It::MenuAction(MenuAction {
            row_key: key.into(),
            action_id: button.id.clone(),
            ..Default::default()
        }))
    };
    let vm = wait_for(&client, &rx, |v| {
        v.self_.is_some() && v.desk.as_ref().is_some_and(|d| d.layout.is_some())
    });
    let layout = vm.desk.unwrap().layout.unwrap();
    press(&layout.key, layout.arrange.as_ref().unwrap());
    let vm = wait_for(&client, &rx, |v| {
        v.desk.as_ref().is_some_and(|d| d.draft.is_some())
    });
    assert_eq!(
        vm.settings_section.unwrap().section(),
        app::SettingsSection::SharedMacs
    );
    let draft = vm.desk.unwrap().draft.unwrap();
    let tile = draft
        .tiles
        .iter()
        .find(|t| t.device_id == "Notebook")
        .unwrap();
    dispatch(It::Desk(DeskIntent {
        op: Some(D::MoveTile(app::MoveTile {
            key: tile.key.clone(),
            x: 1512.,
            y: 85.,
        })),
    }));
    let vm = wait_for(&client, &rx, |v| {
        v.desk
            .as_ref()
            .and_then(|d| d.draft.as_ref())
            .is_some_and(|d| d.modified)
    });
    let draft = vm.desk.unwrap().draft.unwrap();
    assert!(server.desk.writes.lock().unwrap().is_empty());
    press(&draft.key, draft.apply.as_ref().unwrap());
    let vm = wait_for(&client, &rx, |v| {
        v.desk.as_ref().is_some_and(|d| {
            d.draft.is_none()
                && d.layout.as_ref().is_some_and(|l| {
                    l.tiles
                        .iter()
                        .any(|t| t.key == tile.key && t.rect.is_some_and(|r| r.y == 85.))
                })
        })
    });
    let d = vm.desk.unwrap();
    let m = d
        .members
        .iter()
        .find(|m| m.device_id == "Workshop")
        .unwrap();
    let offer = m.share_action.as_ref().unwrap();
    assert!(offer.confirm.is_some() && !m.share);
    press(&m.key, offer);
    wait_for(&client, &rx, |v| {
        v.desk.as_ref().is_some_and(|d| {
            d.members
                .iter()
                .any(|m| m.device_id == "Workshop" && m.share)
        })
    });
    let writes = server.desk.writes.lock().unwrap();
    assert!(
        matches!(&writes[..],[Op::ApplyLayout(change),Op::SetRights(rights)]
        if !change.force && change.base.as_ref().unwrap().lamport==7 && rights.share && rights.device_id=="Workshop")
    );
}
