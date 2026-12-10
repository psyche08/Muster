//! Lane offers (ADR 0452): what a Mac tells one member about its lane
//! endpoints, on the members-only `lane` service of their PeerLink
//! connection. The relay never sees an offer, so it never learns interface
//! kinds or addresses.
//!
//! An offer is per recipient: its `learned` bit says whether the sender
//! holds a learned Thunderbolt binding for that recipient. `run_token`
//! changes whenever the sender restarts or its owner writes `--interface`,
//! which is how a recipient knows to drop a binding it learned.

use std::net::{Ipv4Addr, Ipv6Addr};

use muster_core::canonical::{Reader, Writer};

use super::{LaneBinding, LaneKind};
use crate::Error;

/// Offers of another version are ignored, not refused: a newer peer bumps
/// it only for a change an older one cannot read. Fields a later version
/// appends after these are ignored.
pub const OFFER_VERSION: u8 = 1;
pub const MAX_ENDPOINTS: usize = 8;
pub const MAX_ADDRESSES: usize = 4;
/// A BSD interface name fits `IFNAMSIZ` with its terminator.
const MAX_NAME: usize = 15;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OfferedEndpoint {
    pub kind: LaneKind,
    /// The interface's BSD name on the sender: shown, never matched against
    /// this Mac's own names (except under a named binding of the sender's).
    pub interface: String,
    pub port: u16,
    /// The sender's link on this interface was up when it sent the offer.
    pub up: bool,
    /// fe80::/10 addresses; the dialer adds its own interface as the scope.
    pub link_local: Vec<Ipv6Addr>,
    pub v4: Vec<Ipv4Addr>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaneOffer {
    pub run_token: u64,
    /// The sender holds a learned Thunderbolt binding for the recipient.
    pub learned: bool,
    pub binding: LaneBinding,
    pub endpoints: Vec<OfferedEndpoint>,
}

impl LaneOffer {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(OFFER_VERSION)
            .u64(self.run_token)
            .u8(u8::from(self.learned))
            .str(&self.binding.wire());
        let endpoints = &self.endpoints[..self.endpoints.len().min(MAX_ENDPOINTS)];
        w.u8(endpoints.len() as u8);
        for endpoint in endpoints {
            w.u8(endpoint.kind.code())
                .str(&endpoint.interface)
                .u16(endpoint.port)
                .u8(u8::from(endpoint.up));
            let link_local = &endpoint.link_local[..endpoint.link_local.len().min(MAX_ADDRESSES)];
            w.u8(link_local.len() as u8);
            for address in link_local {
                w.fixed(&address.octets());
            }
            let v4 = &endpoint.v4[..endpoint.v4.len().min(MAX_ADDRESSES)];
            w.u8(v4.len() as u8);
            for address in v4 {
                w.fixed(&address.octets());
            }
        }
        w.finish()
    }

    /// `Ok(None)` for an offer of a version this build does not read.
    pub fn decode(bytes: &[u8]) -> Result<Option<Self>, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != OFFER_VERSION {
            return Ok(None);
        }
        let run_token = r.u64()?;
        let learned = flag(r.u8()?)?;
        let binding = LaneBinding::from_wire(r.str()?);
        let count = usize::from(r.u8()?);
        if count > MAX_ENDPOINTS {
            return Err(Error::Protocol(format!(
                "lane offer with {count} endpoints"
            )));
        }
        let mut endpoints = Vec::with_capacity(count);
        for _ in 0..count {
            let kind = LaneKind::from_code(r.u8()?);
            let interface = name(r.str()?)?;
            let port = r.u16()?;
            let up = flag(r.u8()?)?;
            let mut link_local = Vec::new();
            for _ in 0..bounded(r.u8()?)? {
                let address = Ipv6Addr::from(r.fixed::<16>()?);
                // Only link-local addresses are offered; anything else is
                // dropped, not dialed.
                if address.segments()[0] & 0xffc0 == 0xfe80 {
                    link_local.push(address);
                }
            }
            let mut v4 = Vec::new();
            for _ in 0..bounded(r.u8()?)? {
                v4.push(Ipv4Addr::from(r.fixed::<4>()?));
            }
            endpoints.push(OfferedEndpoint {
                kind,
                interface,
                port,
                up,
                link_local,
                v4,
            });
        }
        // A later version may append fields; they are not read here.
        Ok(Some(Self {
            run_token,
            learned,
            binding,
            endpoints,
        }))
    }
}

fn flag(byte: u8) -> Result<bool, Error> {
    match byte {
        0 => Ok(false),
        1 => Ok(true),
        other => Err(Error::Protocol(format!("lane offer flag {other}"))),
    }
}

fn bounded(count: u8) -> Result<usize, Error> {
    let count = usize::from(count);
    if count > MAX_ADDRESSES {
        return Err(Error::Protocol(format!(
            "lane offer with {count} addresses"
        )));
    }
    Ok(count)
}

/// A peer's interface name is shown as is: bounded and plain.
fn name(text: &str) -> Result<String, Error> {
    if text.len() > MAX_NAME || !text.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return Err(Error::Protocol("lane offer interface name".into()));
    }
    Ok(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer() -> LaneOffer {
        LaneOffer {
            run_token: 0x0123_4567_89ab_cdef,
            learned: true,
            binding: LaneBinding::Auto,
            endpoints: vec![
                OfferedEndpoint {
                    kind: LaneKind::Thunderbolt,
                    interface: "bridge0".into(),
                    port: 50123,
                    up: true,
                    link_local: vec!["fe80::1c2:3ff:fe04:506".parse().unwrap()],
                    v4: vec![Ipv4Addr::new(192, 0, 2, 3)],
                },
                OfferedEndpoint {
                    kind: LaneKind::Wifi,
                    interface: "en0".into(),
                    port: 50124,
                    up: false,
                    link_local: Vec::new(),
                    v4: Vec::new(),
                },
            ],
        }
    }

    #[test]
    fn round_trip_carries_token_learned_bit_and_binding() {
        for binding in [
            LaneBinding::Auto,
            LaneBinding::PeerLink,
            LaneBinding::Kind(LaneKind::Thunderbolt),
            LaneBinding::Kind(LaneKind::Wifi),
            LaneBinding::Kind(LaneKind::Ethernet),
            LaneBinding::Interface("bridge0".into()),
        ] {
            let mut sent = offer();
            sent.binding = binding;
            assert_eq!(LaneOffer::decode(&sent.encode()).unwrap(), Some(sent));
        }
        let mut forgot = offer();
        forgot.learned = false;
        forgot.run_token = 7;
        let decoded = LaneOffer::decode(&forgot.encode()).unwrap().unwrap();
        assert!(!decoded.learned);
        assert_eq!(decoded.run_token, 7);
    }

    #[test]
    fn an_unknown_version_is_ignored_and_appended_fields_are_skipped() {
        let mut bytes = offer().encode();
        bytes[0] = OFFER_VERSION + 1;
        assert_eq!(LaneOffer::decode(&bytes).unwrap(), None);
        let mut extended = offer().encode();
        extended.extend_from_slice(b"a field from a later build");
        assert_eq!(LaneOffer::decode(&extended).unwrap(), Some(offer()));
    }

    #[test]
    fn bounds_and_hostile_fields_are_refused() {
        // Truncated.
        let bytes = offer().encode();
        assert!(LaneOffer::decode(&bytes[..bytes.len() - 1]).is_err());
        // Too many endpoints.
        let mut many = offer();
        many.endpoints = vec![many.endpoints[0].clone(); MAX_ENDPOINTS + 1];
        let encoded = many.encode();
        assert_eq!(
            LaneOffer::decode(&encoded)
                .unwrap()
                .unwrap()
                .endpoints
                .len(),
            MAX_ENDPOINTS,
            "the sender caps what it sends"
        );
        let mut w = Writer::new();
        w.u8(OFFER_VERSION).u64(1).u8(0).str("auto").u8(9);
        assert!(LaneOffer::decode(&w.finish()).is_err());
        // A name that is not a BSD name, and a flag that is not a flag.
        let mut w = Writer::new();
        w.u8(OFFER_VERSION).u64(1).u8(0).str("auto").u8(1);
        w.u8(1).str("en0\u{1b}[31m").u16(1).u8(1).u8(0).u8(0);
        assert!(LaneOffer::decode(&w.finish()).is_err());
        let mut w = Writer::new();
        w.u8(OFFER_VERSION).u64(1).u8(2).str("auto").u8(0);
        assert!(LaneOffer::decode(&w.finish()).is_err());
    }

    #[test]
    fn only_link_local_v6_addresses_are_kept() {
        let mut sent = offer();
        sent.endpoints[0].link_local = vec![
            "fe80::1".parse().unwrap(),
            "2001:db8::1".parse().unwrap(),
            "febf::2".parse().unwrap(),
        ];
        let decoded = LaneOffer::decode(&sent.encode()).unwrap().unwrap();
        assert_eq!(
            decoded.endpoints[0].link_local,
            vec![
                "fe80::1".parse::<Ipv6Addr>().unwrap(),
                "febf::2".parse::<Ipv6Addr>().unwrap()
            ]
        );
    }
}
