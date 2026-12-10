use super::*;

const UP: u32 = IFF_UP | IFF_RUNNING;

fn port(name: &str, index: u32, active: bool) -> Raw {
    Raw {
        name: name.into(),
        index,
        if_type: 0x06,
        flags: UP,
        functional: Functional::Wired,
        thunderbolt_port: true,
        media_active: Some(active),
        ..Default::default()
    }
}

fn bridge(name: &str, index: u32, members: Option<&[&str]>, media: Option<bool>) -> Raw {
    Raw {
        name: name.into(),
        index,
        if_type: IFT_BRIDGE,
        flags: UP,
        functional: Functional::Unknown,
        members: members.map(|m| m.iter().map(|s| s.to_string()).collect()),
        media_active: media,
        v4: vec![Ipv4Addr::new(192, 0, 2, 3)],
        v6_link_local: vec!["fe80::1".parse().unwrap()],
        ..Default::default()
    }
}

fn plain(name: &str, index: u32, functional: Functional) -> Raw {
    Raw {
        name: name.into(),
        index,
        if_type: 0x06,
        flags: UP,
        functional,
        media_active: Some(true),
        v4: vec![Ipv4Addr::new(198, 51, 100, index as u8)],
        ..Default::default()
    }
}

/// A Mac like the owner's: a Thunderbolt Bridge over three ports, Wi-Fi, a
/// USB Ethernet adapter, and everything a lane must never bind.
fn fixture() -> Vec<Raw> {
    let mut loopback = plain("lo0", 1, Functional::Loopback);
    loopback.if_type = IFT_LOOP;
    loopback.flags |= IFF_LOOPBACK;
    let vm_bridge = bridge("bridge100", 30, Some(&["vmenet0"]), Some(true));
    let mut standalone = port("en5", 21, true);
    standalone.v4 = vec![Ipv4Addr::new(169, 254, 10, 2)];
    vec![
        loopback,
        plain("en0", 11, Functional::WifiInfra),
        port("en1", 12, true),
        port("en2", 13, false),
        port("en3", 14, false),
        bridge("bridge0", 15, Some(&["en1", "en2", "en3"]), Some(true)),
        plain("en7", 16, Functional::Wired),
        plain("utun3", 17, Functional::Unknown),
        plain("awdl0", 18, Functional::WifiAwdl),
        plain("llw0", 19, Functional::Unknown),
        plain("anpi0", 20, Functional::Wired),
        standalone,
        plain("ap1", 22, Functional::WifiInfra),
        plain("vmenet0", 23, Functional::Wired),
        vm_bridge,
        bridge("bridge1", 31, Some(&["en7"]), Some(true)),
        bridge("bridge2", 32, None, None),
    ]
}

fn find<'a>(interfaces: &'a [Interface], name: &str) -> Option<&'a Interface> {
    interfaces.iter().find(|i| i.name == name)
}

#[test]
fn classification_table() {
    let interfaces = classify(&fixture());
    // (name, kind, up, member)
    let table = [
        ("en0", Kind::Wifi, true, false),
        ("en1", Kind::Thunderbolt, true, true),
        ("en2", Kind::Thunderbolt, false, true),
        ("en3", Kind::Thunderbolt, false, true),
        ("bridge0", Kind::Thunderbolt, true, false),
        // A member of bridge1, so never a lane of its own.
        ("en7", Kind::Ethernet, true, true),
        ("en5", Kind::Thunderbolt, true, false),
        ("bridge1", Kind::Other, true, false),
        // Its members could not be read: bindable by name only, as Other.
        ("bridge2", Kind::Other, false, false),
    ];
    for (name, kind, up, member) in table {
        let interface = find(&interfaces, name).unwrap_or_else(|| panic!("{name} is listed"));
        assert_eq!(interface.kind, kind, "{name} kind");
        assert_eq!(interface.up, up, "{name} up");
        assert_eq!(interface.member, member, "{name} member");
    }
    for name in ["lo0", "utun3", "awdl0", "llw0", "anpi0", "ap1", "bridge100"] {
        assert!(find(&interfaces, name).is_none(), "{name} is excluded");
    }
    assert_eq!(
        find(&interfaces, "bridge0").unwrap().members,
        vec!["en1", "en2", "en3"]
    );
}

/// What musterd hands muster-net: no bridge member, even one with an
/// address of its own, and every other interface, even one without an
/// address yet (status names it).
#[test]
fn lane_candidates_drop_bridge_members_and_keep_interfaces_without_an_address() {
    let mut raws = fixture();
    raws.iter_mut()
        .find(|r| r.name == "en1")
        .unwrap()
        .v4
        .push(Ipv4Addr::new(192, 0, 2, 9));
    raws.iter_mut()
        .find(|r| r.name == "en0")
        .unwrap()
        .v4
        .clear();
    let names: Vec<String> = lane_candidates(classify(&raws))
        .into_iter()
        .map(|interface| interface.name)
        .collect();
    assert_eq!(names, vec!["en0", "bridge0", "en5", "bridge1", "bridge2"]);
}

/// Bridged virtual machine networking: macOS builds `bridge100` over the
/// Mac's Wi-Fi and the VM's port, and en0 keeps its own addresses. The
/// system bridge is left out, so en0 is not its member: Wi-Fi stays a lane
/// interface while the VM runs.
#[test]
fn a_member_of_a_bridge_left_out_stays_a_lane_interface() {
    let mut raws = fixture();
    raws.retain(|r| r.name != "bridge100");
    raws.push(bridge(
        "bridge100",
        30,
        Some(&["en0", "vmenet0"]),
        Some(true),
    ));
    let interfaces = classify(&raws);
    assert!(find(&interfaces, "bridge100").is_none());
    let en0 = find(&interfaces, "en0").expect("en0 is listed");
    assert_eq!((en0.kind, en0.up, en0.member), (Kind::Wifi, true, false));
    assert!(
        lane_candidates(interfaces)
            .iter()
            .any(|interface| interface.name == "en0")
    );
}

#[test]
fn bridge_link_follows_its_media_else_its_thunderbolt_members() {
    let up = |raws: &[Raw]| find(&classify(raws), "bridge0").unwrap().up;
    let mut raws = fixture();
    // bridge0's own media wins when it reports one.
    raws.iter_mut()
        .find(|r| r.name == "bridge0")
        .unwrap()
        .media_active = Some(false);
    assert!(!up(&raws));
    // Without its own media: up while any Thunderbolt member is.
    raws.iter_mut()
        .find(|r| r.name == "bridge0")
        .unwrap()
        .media_active = None;
    assert!(up(&raws));
    raws.iter_mut()
        .find(|r| r.name == "en1")
        .unwrap()
        .media_active = Some(false);
    assert!(!up(&raws));
    // Not running is down whatever the media says.
    raws.iter_mut()
        .find(|r| r.name == "en2")
        .unwrap()
        .media_active = Some(true);
    assert!(up(&raws));
    raws.iter_mut().find(|r| r.name == "bridge0").unwrap().flags = IFF_UP;
    assert!(!up(&raws));
}

#[test]
fn a_system_bridge_counts_only_with_a_thunderbolt_member() {
    let mut raws = fixture();
    raws.push(port("en9", 40, true));
    raws.push(bridge("bridge101", 41, Some(&["en9"]), Some(true)));
    let interfaces = classify(&raws);
    assert_eq!(
        find(&interfaces, "bridge101").unwrap().kind,
        Kind::Thunderbolt
    );
    assert!(find(&interfaces, "bridge100").is_none());
}

#[test]
fn exclusions_match_only_whole_prefixes() {
    // "apple0" is not the access point interface, "lost0" not loopback.
    let raws = vec![
        plain("apple0", 50, Functional::Wired),
        plain("lost0", 51, Functional::Wired),
    ];
    let interfaces = classify(&raws);
    assert_eq!(interfaces.len(), 2);
    assert!(interfaces.iter().all(|i| i.kind == Kind::Ethernet));
}

#[test]
fn embedded_scope_is_cleared_from_link_local_addresses_only() {
    let embedded: Ipv6Addr = "fe80:4::1".parse().unwrap();
    assert_eq!(
        without_embedded_scope(embedded),
        "fe80::1".parse::<Ipv6Addr>().unwrap()
    );
    let global: Ipv6Addr = "2001:db8:4::1".parse().unwrap();
    assert_eq!(without_embedded_scope(global), global);
    assert!(is_link_local(&"fe80::1".parse().unwrap()));
    assert!(is_link_local(&"febf::1".parse().unwrap()));
    assert!(!is_link_local(&"fec0::1".parse().unwrap()));
}

/// One `kern_event_msg` as the kernel lays it out, with `net_event_data`
/// and `extra` trailing bytes (the rest of `kev_in_data`, for example).
fn message(subclass: u32, code: u32, name: &str, unit: u32, extra: usize) -> Vec<u8> {
    message_from(
        KEV_VENDOR_APPLE,
        KEV_NETWORK_CLASS,
        subclass,
        code,
        name,
        unit,
        extra,
    )
}

fn message_from(
    vendor: u32,
    class: u32,
    subclass: u32,
    code: u32,
    name: &str,
    unit: u32,
    extra: usize,
) -> Vec<u8> {
    let mut data = Vec::new();
    data.extend_from_slice(&2u32.to_ne_bytes());
    data.extend_from_slice(&unit.to_ne_bytes());
    let mut padded = [0u8; 16];
    padded[..name.len()].copy_from_slice(name.as_bytes());
    data.extend_from_slice(&padded);
    data.extend(std::iter::repeat_n(0xaa, extra));
    let total = (KEV_HEADER + data.len()) as u32;
    let mut out = Vec::new();
    for word in [total, vendor, class, subclass, 7, code] {
        out.extend_from_slice(&word.to_ne_bytes());
    }
    out.extend_from_slice(&data);
    out
}

#[test]
fn decodes_link_and_address_events() {
    let event = |kind, interface: &str| Event {
        kind,
        interface: interface.into(),
    };
    assert_eq!(
        decode_events(&message(2, 12, "en", 1, 0)),
        vec![event(EventKind::LinkOff, "en1")]
    );
    assert_eq!(
        decode_events(&message(2, 13, "bridge", 0, 0)),
        vec![event(EventKind::LinkOn, "bridge0")]
    );
    // kev_in_data: the address, netmask, broadcast and so on follow.
    assert_eq!(
        decode_events(&message(1, 1, "bridge", 0, 28)),
        vec![event(EventKind::Address, "bridge0")]
    );
    // kev_in6_data: a sockaddr_in6 and lifetimes follow.
    for code in [1, 2, 3, 4, 5] {
        assert_eq!(
            decode_events(&message(6, code, "en", 0, 60)),
            vec![event(EventKind::Address, "en0")],
            "inet6 code {code}"
        );
    }
    assert_eq!(
        decode_events(&message(2, 9, "en", 8, 0)),
        vec![event(EventKind::Attached, "en8")]
    );
    assert_eq!(
        decode_events(&message(2, 11, "en", 8, 0)),
        vec![event(EventKind::Detached, "en8")]
    );
}

#[test]
fn decodes_several_messages_and_skips_others() {
    let mut buffer = message(2, 12, "en", 1, 0);
    // Another vendor, another class, and a data-link code that says nothing
    // about the link (a multicast address added).
    buffer.extend(message_from(2, KEV_NETWORK_CLASS, 2, 12, "en", 2, 0));
    buffer.extend(message_from(KEV_VENDOR_APPLE, 3, 2, 12, "en", 3, 0));
    buffer.extend(message(2, 7, "en", 4, 0));
    buffer.extend(message(2, 13, "en", 1, 0));
    let names: Vec<(EventKind, String)> = decode_events(&buffer)
        .into_iter()
        .map(|e| (e.kind, e.interface))
        .collect();
    assert_eq!(
        names,
        vec![
            (EventKind::LinkOff, "en1".to_string()),
            (EventKind::LinkOn, "en1".to_string())
        ]
    );
}

#[test]
fn truncated_and_malformed_messages_are_skipped() {
    let whole = message(2, 12, "en", 1, 0);
    assert!(decode_events(&whole[..whole.len() - 1]).is_empty());
    assert!(decode_events(&whole[..10]).is_empty());
    assert!(decode_events(&[]).is_empty());
    // A total size smaller than the header ends the read.
    let mut short = whole.clone();
    short[..4].copy_from_slice(&8u32.to_ne_bytes());
    assert!(decode_events(&short).is_empty());
    // A name that is not a BSD name.
    assert!(decode_events(&message(2, 12, "e/n", 1, 0)).is_empty());
    // A data-link event without its net_event_data.
    let mut bare = Vec::new();
    for word in [24u32, KEV_VENDOR_APPLE, KEV_NETWORK_CLASS, 2, 1, 12] {
        bare.extend_from_slice(&word.to_ne_bytes());
    }
    assert!(decode_events(&bare).is_empty());
}

#[test]
fn debounce_coalesces_a_burst_into_one_signal() {
    let t0 = Instant::now();
    let ms = |n: u64| t0 + Duration::from_millis(n);
    let mut debounce = Debounce::default();
    assert_eq!(debounce.deadline(), None);
    assert_eq!(debounce.take_due(t0), None);
    debounce.note(ms(0), "en1");
    debounce.note(ms(50), "bridge0");
    debounce.note(ms(120), "en1");
    assert_eq!(debounce.deadline(), Some(ms(220)));
    assert_eq!(debounce.take_due(ms(219)), None);
    assert_eq!(
        debounce.take_due(ms(220)),
        Some(vec!["bridge0".to_string(), "en1".to_string()])
    );
    assert_eq!(debounce.deadline(), None);
}

#[test]
fn a_storm_is_signalled_at_the_cap() {
    let t0 = Instant::now();
    let mut debounce = Debounce::default();
    let mut signals = 0;
    for step in 0..20u64 {
        let now = t0 + Duration::from_millis(step * 50);
        if debounce.take_due(now).is_some() {
            signals += 1;
        }
        debounce.note(now, "en0");
    }
    // Events every 50 ms for a second: one signal every 300 ms, not none.
    assert_eq!(signals, 3);
}
