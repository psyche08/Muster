//! Network interfaces for the desk lanes (ADR 0452): what kind each
//! interface is, whether its link is up, and whether a lane may bind it.
//!
//! The facts come from the operating system (`macos::netif` reads them with
//! `getifaddrs`, interface ioctls and IOKit); the rules here are OS-free, so
//! they are checked on every host. Interfaces are told apart by type, never
//! by their localised or renameable names: Thunderbolt by IOKit ancestry,
//! Wi-Fi and Ethernet by the functional type the kernel reports.
//!
//! The kernel-event decoder and the debounce the watcher uses are here too.
//! Other systems have no reader and no watcher: no lane is ever offered there.

use std::collections::{BTreeSet, HashMap};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::time::{Duration, Instant};

/// What a lane interface is, from its type and ancestry.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Kind {
    /// A Thunderbolt IP port, or a bridge with one among its members (the
    /// Thunderbolt Bridge).
    Thunderbolt,
    Wifi,
    Ethernet,
    Other,
}

/// `SIOCGIFFUNCTIONALTYPE`'s answer (`IFRTYPE_FUNCTIONAL_*` in net/if.h).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Functional {
    #[default]
    Unknown,
    Loopback,
    Wired,
    WifiInfra,
    WifiAwdl,
    Cellular,
    Coprocessor,
    CompanionLink,
    Management,
}

impl Functional {
    pub fn from_raw(raw: u32) -> Self {
        match raw {
            1 => Self::Loopback,
            2 => Self::Wired,
            3 => Self::WifiInfra,
            4 => Self::WifiAwdl,
            5 => Self::Cellular,
            6 => Self::Coprocessor,
            7 => Self::CompanionLink,
            8 => Self::Management,
            _ => Self::Unknown,
        }
    }
}

/// `if_data.ifi_type` of a bridge (`IFT_BRIDGE`, net/if_types.h).
pub const IFT_BRIDGE: u8 = 0xd1;
/// `IFT_LOOP`.
pub const IFT_LOOP: u8 = 0x18;
/// `IFF_UP`, `IFF_LOOPBACK` and `IFF_RUNNING` (net/if.h).
pub const IFF_UP: u32 = 0x1;
pub const IFF_LOOPBACK: u32 = 0x8;
pub const IFF_RUNNING: u32 = 0x40;

/// Name prefixes of interfaces a lane never uses: loopback, tunnels and VPNs,
/// Apple Wireless Direct Link and its low-latency companion, the Apple
/// Neural/accessory links, the access-point interface, and virtual machine
/// networking. Matched only as the prefix of `<prefix><unit>`.
const EXCLUDED: &[&str] = &[
    "lo", "utun", "ipsec", "awdl", "llw", "anpi", "ap", "vmenet", "gif", "stf", "pktap",
];
/// Bridges from this unit up are made by Internet Sharing and virtual
/// machines; one is a lane interface only with a Thunderbolt member.
const SYSTEM_BRIDGE_UNIT: u32 = 100;

/// What the operating system says about one interface, before any rule.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Raw {
    pub name: String,
    pub index: u32,
    /// `if_data.ifi_type`.
    pub if_type: u8,
    /// `IFF_*` flags.
    pub flags: u32,
    pub functional: Functional,
    /// An `AppleThunderboltIPPort` is among its IOKit providers.
    pub thunderbolt_port: bool,
    /// A bridge's member interfaces; `None` when they could not be read.
    pub members: Option<Vec<String>>,
    /// `SIOCGIFMEDIA`: `Some(active)` when the interface reports a valid
    /// media status.
    pub media_active: Option<bool>,
    pub v4: Vec<Ipv4Addr>,
    /// fe80::/10 addresses, without the scope the kernel embeds.
    pub v6_link_local: Vec<Ipv6Addr>,
}

/// One interface after the rules.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Interface {
    pub name: String,
    pub index: u32,
    pub kind: Kind,
    /// Administratively up, running, and its link (media) active.
    pub up: bool,
    pub v4: Vec<Ipv4Addr>,
    pub v6_link_local: Vec<Ipv6Addr>,
    /// A bridge's members: their link events are this bridge's.
    pub members: Vec<String>,
    /// A member of a bridge this list keeps. Its link is its bridge's, so a
    /// lane never binds it, even should it hold an address. A member of a
    /// bridge left out (a virtual machine's `bridge100` over the Mac's
    /// Wi-Fi) is not marked: it is an interface of its own.
    pub member: bool,
}

/// The interfaces a lane may bind: every classified interface but a bridge
/// member. One without an address is kept, so status can name it; a lane
/// binds it only once it has one.
pub fn lane_candidates(interfaces: Vec<Interface>) -> Vec<Interface> {
    interfaces
        .into_iter()
        .filter(|interface| !interface.member)
        .collect()
}

/// `<prefix><decimal unit>`: the unit, when `name` has that shape.
fn unit(name: &str, prefix: &str) -> Option<u32> {
    let rest = name.strip_prefix(prefix)?;
    if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
}

fn excluded(raw: &Raw) -> bool {
    raw.if_type == IFT_LOOP
        || raw.flags & IFF_LOOPBACK != 0
        || matches!(
            raw.functional,
            Functional::Loopback
                | Functional::WifiAwdl
                | Functional::Cellular
                | Functional::Coprocessor
                | Functional::CompanionLink
                | Functional::Management
        )
        || EXCLUDED
            .iter()
            .any(|prefix| unit(&raw.name, prefix).is_some())
}

/// Classifies every interface the system reported. Excluded interfaces are
/// left out; members of the bridges kept are kept and marked, so their
/// events can be attributed to their bridge.
pub fn classify(raws: &[Raw]) -> Vec<Interface> {
    let by_name: HashMap<&str, &Raw> = raws.iter().map(|r| (r.name.as_str(), r)).collect();
    let mut members: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for raw in raws {
        if excluded(raw) {
            continue;
        }
        let bridge = raw.if_type == IFT_BRIDGE;
        let member_raws: Vec<&Raw> = raw
            .members
            .iter()
            .flatten()
            .filter_map(|name| by_name.get(name.as_str()).copied())
            .collect();
        let thunderbolt_members: Vec<&Raw> = member_raws
            .iter()
            .copied()
            .filter(|m| m.thunderbolt_port)
            .collect();
        let kind = if raw.thunderbolt_port || (bridge && !thunderbolt_members.is_empty()) {
            Kind::Thunderbolt
        } else if raw.functional == Functional::WifiInfra {
            Kind::Wifi
        } else if raw.functional == Functional::Wired && !bridge {
            Kind::Ethernet
        } else {
            Kind::Other
        };
        if bridge
            && kind != Kind::Thunderbolt
            && unit(&raw.name, "bridge").is_some_and(|u| u >= SYSTEM_BRIDGE_UNIT)
        {
            continue;
        }
        let running = raw.flags & IFF_UP != 0 && raw.flags & IFF_RUNNING != 0;
        let link = match raw.media_active {
            Some(active) => active,
            // A bridge without a media status of its own is up while a
            // member is: its Thunderbolt members when it has any.
            None if bridge => {
                let ports = if thunderbolt_members.is_empty() {
                    &member_raws
                } else {
                    &thunderbolt_members
                };
                ports.iter().any(|m| m.media_active == Some(true))
            }
            None => true,
        };
        if bridge {
            members.extend(raw.members.iter().flatten().cloned());
        }
        out.push(Interface {
            name: raw.name.clone(),
            index: raw.index,
            kind,
            up: running && link,
            v4: raw.v4.clone(),
            v6_link_local: raw.v6_link_local.clone(),
            members: raw.members.clone().unwrap_or_default(),
            member: false,
        });
    }
    // Only a bridge kept above carries its members' traffic. A member of
    // one left out (an excluded or system bridge, such as the one bridged
    // virtual machine networking builds over en0) keeps its own addresses
    // and link, so it stays an interface of its own.
    for interface in &mut out {
        interface.member = members.contains(&interface.name);
    }
    out
}

/// Clears the scope the BSD kernel embeds in bytes 2 and 3 of a link-local
/// address it reports (`fe80:4::1` is `fe80::1` on the interface with index
/// 4). Other addresses are returned as they are.
pub fn without_embedded_scope(address: Ipv6Addr) -> Ipv6Addr {
    let mut octets = address.octets();
    if octets[0] == 0xfe && octets[1] & 0xc0 == 0x80 {
        octets[2] = 0;
        octets[3] = 0;
    }
    Ipv6Addr::from(octets)
}

/// `fe80::/10`.
pub fn is_link_local(address: &Ipv6Addr) -> bool {
    let octets = address.octets();
    octets[0] == 0xfe && octets[1] & 0xc0 == 0x80
}

// Kernel events (sys/kern_event.h, net/net_kev.h, net/if_var.h).
pub const KEV_VENDOR_APPLE: u32 = 1;
pub const KEV_NETWORK_CLASS: u32 = 1;
pub const KEV_ANY_SUBCLASS: u32 = 0;
const KEV_INET_SUBCLASS: u32 = 1;
const KEV_DL_SUBCLASS: u32 = 2;
const KEV_INET6_SUBCLASS: u32 = 6;
/// `KEV_MSG_HEADER_SIZE`: six `u32`s before `event_data`.
pub const KEV_HEADER: usize = 24;
/// `struct net_event_data`: family, unit, then a 16-byte name.
const NET_EVENT_DATA: usize = 4 + 4 + 16;

/// A kernel network event that can change what a lane sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventKind {
    LinkOn,
    LinkOff,
    Attached,
    Detached,
    /// Flags or media were set.
    Flags,
    /// An IPv4 or IPv6 address appeared, changed or was deleted.
    Address,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub kind: EventKind,
    /// The interface's BSD name, `if_name` and `if_unit` joined.
    pub interface: String,
}

fn kind_of(subclass: u32, code: u32) -> Option<EventKind> {
    match (subclass, code) {
        (KEV_DL_SUBCLASS, 13) => Some(EventKind::LinkOn),
        (KEV_DL_SUBCLASS, 12) => Some(EventKind::LinkOff),
        (KEV_DL_SUBCLASS, 9) => Some(EventKind::Attached),
        (KEV_DL_SUBCLASS, 10 | 11) => Some(EventKind::Detached),
        // KEV_DL_SIFFLAGS, KEV_DL_SIFMEDIA.
        (KEV_DL_SUBCLASS, 1 | 5) => Some(EventKind::Flags),
        // KEV_INET_NEW_ADDR, KEV_INET_CHANGED_ADDR, KEV_INET_ADDR_DELETED.
        (KEV_INET_SUBCLASS, 1..=3) => Some(EventKind::Address),
        // KEV_INET6_NEW_USER_ADDR through KEV_INET6_NEW_RTADV_ADDR; a
        // changed address is one whose duplicate address detection ended.
        (KEV_INET6_SUBCLASS, 1..=5) => Some(EventKind::Address),
        _ => None,
    }
}

fn word(bytes: &[u8], at: usize) -> Option<u32> {
    bytes
        .get(at..at + 4)
        .map(|b| u32::from_ne_bytes(b.try_into().expect("four bytes")))
}

/// Decodes the kernel event messages in one read (`kern_event_msg`, native
/// byte order). Messages of other vendors, classes and codes, and truncated
/// ones, are skipped.
pub fn decode_events(buffer: &[u8]) -> Vec<Event> {
    let mut events = Vec::new();
    let mut at = 0;
    while let Some(total) = word(buffer, at) {
        let total = total as usize;
        if total < KEV_HEADER || at + total > buffer.len() {
            break;
        }
        let message = &buffer[at..at + total];
        at += total;
        let (Some(vendor), Some(class), Some(subclass), Some(code)) = (
            word(message, 4),
            word(message, 8),
            word(message, 12),
            word(message, 20),
        ) else {
            continue;
        };
        if vendor != KEV_VENDOR_APPLE || class != KEV_NETWORK_CLASS {
            continue;
        }
        let Some(kind) = kind_of(subclass, code) else {
            continue;
        };
        // Every event above starts its data with `net_event_data`.
        let Some(data) = message.get(KEV_HEADER..KEV_HEADER + NET_EVENT_DATA) else {
            continue;
        };
        let if_unit = word(data, 4).expect("in bounds");
        let name = &data[8..24];
        let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
        let Ok(name) = std::str::from_utf8(&name[..end]) else {
            continue;
        };
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric()) {
            continue;
        }
        events.push(Event {
            kind,
            interface: format!("{name}{if_unit}"),
        });
    }
    events
}

/// How long the watcher waits after a network event for the rest of its
/// burst before it signals once.
pub const DEBOUNCE: Duration = Duration::from_millis(100);
/// A burst longer than this is signalled anyway, so a storm of events
/// cannot hold a change back.
pub const DEBOUNCE_CAP: Duration = Duration::from_millis(300);

/// Coalesces a burst of kernel events into one signal naming every
/// interface the burst touched.
#[derive(Debug, Default)]
pub struct Debounce {
    first: Option<Instant>,
    last: Option<Instant>,
    touched: BTreeSet<String>,
}

impl Debounce {
    pub fn note(&mut self, now: Instant, interface: &str) {
        if self.first.is_none() {
            self.first = Some(now);
        }
        self.last = Some(now);
        self.touched.insert(interface.to_string());
    }

    /// When the pending burst is due, if one is pending.
    pub fn deadline(&self) -> Option<Instant> {
        let (first, last) = (self.first?, self.last?);
        Some((last + DEBOUNCE).min(first + DEBOUNCE_CAP))
    }

    /// The touched interfaces, once the burst is due.
    pub fn take_due(&mut self, now: Instant) -> Option<Vec<String>> {
        if self.deadline()? > now {
            return None;
        }
        self.first = None;
        self.last = None;
        Some(std::mem::take(&mut self.touched).into_iter().collect())
    }
}

#[cfg(test)]
mod tests;
