use super::*;
use crate::update::menu_bar::tests as fixtures;

fn state() -> State {
    let mut s = fixtures::desktop();
    s.screen = Screen::Settings;
    s.settings_section = Some(app::SettingsTarget {
        section: app::SettingsSection::Access as i32,
        id: 7,
    });
    let net = s.network.as_mut().unwrap();
    net.network_id = "studio".into();
    net.access_mode = "advanced".into();
    net.members[2].kind = "server".into();
    s.policy = Some(v1::Policy {
        offer_agent: true,
        offer_terminal: true,
        ax_allowlist: vec!["org.example.Editor".into()],
        open_ports: vec!["tcp/443".into()],
        service_grants: Some(v1::ServiceGrants {
            network: Some(v1::GrantSet {
                rules: vec![v1::DeviceGrant {
                    scope: "net:tcp/443".into(),
                    device_ids: vec!["mac-b".into()],
                    keyboard: false,
                }],
                all_devices: false,
            }),
            ..Default::default()
        }),
        ..Default::default()
    });
    s
}

fn act(kind: Kind, scope: &str) -> Action {
    Action {
        kind: kind as i32,
        scope: scope.into(),
        ..Default::default()
    }
}

#[tokio::test]
async fn review_is_bound_to_page_member_and_revision() {
    let dir = tempfile::tempdir().unwrap();
    let ctx = fixtures::context(dir.path()).await;
    let mut s = state();
    for refresh in ["member", "page", "network", "policy"] {
        let mut a = Action {
            service: Service::Tasks as i32,
            revision: s.receiver_revision,
            ..act(Kind::Begin, "")
        };
        action(&mut s, &ctx, a.clone());
        a.kind = Kind::Offer as i32;
        a.enabled = true;
        action(&mut s, &ctx, a.clone());
        assert!(!view(&s).unwrap().changed);
        for kind in [Kind::Offer, Kind::Review] {
            a.kind = kind as i32;
            a.revision = s.receiver_revision;
            action(&mut s, &ctx, a.clone());
        }
        s.network.as_mut().unwrap().members[1].connected = false;
        retire_stale(&mut s);
        assert!(view(&s).unwrap().reviewing);
        let mut expected = s.policy.clone().unwrap();
        expected.offer_tasks = true;
        assert_eq!(s.receiver_draft.as_ref().unwrap().policy(), expected);
        match refresh {
            "member" => s.network.as_mut().unwrap().members[1].fingerprint.push('x'),
            "page" => s.settings_section.as_mut().unwrap().id += 1,
            "network" => s.network.as_mut().unwrap().network_id.push('a'),
            _ => s.policy.as_mut().unwrap().offer_agent = false,
        }
        a.kind = Kind::Save as i32;
        a.revision = s.receiver_revision;
        action(&mut s, &ctx, a);
        assert!(s.receiver_draft.is_none());
        assert!(!s.policy.as_ref().unwrap().offer_tasks);
    }
}

#[test]
fn basic_retains_detailed_selectors_and_only_clears_ports_explicitly() {
    let mut s = state();
    s.network.as_mut().unwrap().access_mode = "basic".into();
    let mut d = Draft::new(Source::read(&s).unwrap(), Service::Network);
    for kind in [Kind::OpenPort, Kind::ClosePort] {
        d.edit(&act(kind, "tcp/443"));
    }
    for kind in [Kind::Add, Kind::Remove, Kind::Assign] {
        d.edit(&Action {
            device_id: "mac-b".into(),
            ..act(kind, "net:tcp/443")
        });
    }
    d.edit(&Action {
        audience: Audience::Inherit as i32,
        ..act(Kind::Audience, "")
    });
    assert!(!d.changed());
    d.edit(&Action {
        enabled: true,
        ..act(Kind::ClearSavedPorts, "")
    });
    assert!(d.policy().open_ports.is_empty());
    assert_eq!(
        d.policy().service_grants,
        s.policy.as_ref().unwrap().service_grants
    );
    s.receiver_draft = Some(Box::new(d));
    let v = view(&s).unwrap();
    assert!(v.rules.is_empty() && v.open_ports.is_empty() && v.clearing_saved_ports);
    assert_eq!((v.retained_rules, v.saved_ports), (1, 1));
    s.receiver_draft
        .as_mut()
        .unwrap()
        .edit(&act(Kind::ClearSavedPorts, ""));
    assert!(!view(&s).unwrap().changed);
}

#[test]
fn advanced_ports_and_per_member_scopes_are_distinct() {
    let s = state();
    let mut d = Draft::new(Source::read(&s).unwrap(), Service::Network);
    for bad in ["tcp/", "udp/0", "invalid", "tcp/65536", "tcp/443"] {
        d.edit(&act(Kind::OpenPort, bad));
        assert!(!d.error.is_empty() && !d.changed());
    }
    for bad in ["agents", "net:tcp/0", "net:udp/65536", "net:tcp/443"] {
        d.edit(&act(Kind::Add, bad));
        assert!(!d.error.is_empty() && !d.changed());
    }
    d.edit(&act(Kind::OpenPort, " UDP/53 "));
    d.edit(&act(Kind::ClosePort, "tcp/443"));
    assert_eq!(d.policy().open_ports, ["udp/53"]);
    assert_eq!(d.policy().service_grants, s.policy.unwrap().service_grants);
    d.edit(&act(Kind::Add, "net:udp/53"));
    for id in ["mac-a", "mac-c", "unknown"] {
        d.edit(&Action {
            device_id: id.into(),
            enabled: true,
            ..act(Kind::Assign, "net:udp/53")
        });
    }
    d.edit(&act(Kind::Review, ""));
    assert!(!d.reviewing && !d.error.is_empty());
    d.edit(&Action {
        device_id: "mac-b".into(),
        enabled: true,
        ..act(Kind::Assign, "net:udp/53")
    });
    d.edit(&act(Kind::Review, ""));
    assert!(d.reviewing && d.error.is_empty());
    assert_eq!(d.rules[1].device_ids, ["mac-b"]);
    assert_eq!(d.policy().offer_network, None);
}

#[test]
fn only_desktop_editor_can_manage_desktop_grants() {
    let mut s = state();
    for service in [Service::Agents, Service::Terminals, Service::Desktop] {
        let mut d = Draft::new(Source::read(&s).unwrap(), service);
        d.edit(&Action {
            audience: Audience::Assigned as i32,
            ..act(Kind::Audience, "")
        });
        d.edit(&act(Kind::Add, "net:*"));
        assert!(d.rules.is_empty());
        d.edit(&act(Kind::Review, ""));
        assert!(d.reviewing); // explicit empty set denies everyone
        let p = d.policy();
        assert_eq!(p.ax_allowlist, ["org.example.Editor"]);
        assert_eq!(
            p.service_grants.unwrap().manages_desktop,
            service == Service::Desktop
        );
    }
    s.network.as_mut().unwrap().members[0].kind = "server".into();
    assert!(
        !view(&s)
            .unwrap()
            .services
            .iter()
            .any(|r| r.service() == Service::Desktop)
    );
    s.embedded = true;
    assert!(view(&s).is_none());
}
