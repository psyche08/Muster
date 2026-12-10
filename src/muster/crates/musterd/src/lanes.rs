//! This Mac's desk lane interfaces (ADR 0452): muster-platform's interface
//! reader and kernel-event watcher, as muster-net's `InterfaceSource`.
//!
//! The source is installed with the desk adapter. muster-net reads it only
//! while the desk wants a lane to some member; until then no interface is
//! read, no event socket is open and no lane socket is bound.

use std::sync::Mutex;

use muster_net::lane::{InterfaceChange, InterfaceSource, LaneKind, LocalInterface};
use muster_platform::macos::netif as mac;
use muster_platform::netif::{Interface, Kind};
use tokio::sync::mpsc;

#[derive(Default)]
pub(crate) struct MacInterfaces {
    /// The watcher behind the last change stream handed out. A new stream
    /// replaces it; a dropped stream stops it at its next event.
    watcher: Mutex<Option<mac::Watcher>>,
}

fn kind(kind: Kind) -> LaneKind {
    match kind {
        Kind::Thunderbolt => LaneKind::Thunderbolt,
        Kind::Wifi => LaneKind::Wifi,
        Kind::Ethernet => LaneKind::Ethernet,
        Kind::Other => LaneKind::Other,
    }
}

fn local(interface: Interface) -> LocalInterface {
    LocalInterface {
        index: interface.index,
        name: interface.name,
        kind: kind(interface.kind),
        up: interface.up,
        v4: interface.v4,
        v6_link_local: interface.v6_link_local,
        members: interface.members,
    }
}

impl InterfaceSource for MacInterfaces {
    /// Every interface a lane could bind, with an address or not (status
    /// names an interface that is down). A bridge member never: its link
    /// is its bridge's.
    fn snapshot(&self) -> Vec<LocalInterface> {
        mac::read()
            .into_iter()
            .filter(|interface| !interface.member)
            .map(local)
            .collect()
    }

    fn watch(&self) -> Option<mpsc::UnboundedReceiver<InterfaceChange>> {
        let (sender, receiver) = mpsc::unbounded_channel();
        let watcher = mac::watch(Box::new(move |touched| {
            sender.send(InterfaceChange { touched }).is_ok()
        }));
        match watcher {
            Ok(watcher) => {
                // The previous watcher, if any, stops here.
                *self.watcher.lock().unwrap() = Some(watcher);
                Some(receiver)
            }
            Err(error) => {
                log::warn!(
                    "desk lanes: no network events ({error}); reading interfaces each second"
                );
                None
            }
        }
    }
}
