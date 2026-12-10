//! The macOS facts behind the desk lanes' interface view (ADR 0452).
//!
//! - [`read`] lists every interface with `getifaddrs`, asks each for its
//!   functional type (`SIOCGIFFUNCTIONALTYPE`) and media status
//!   (`SIOCGIFMEDIA`), asks each bridge for its members (`SIOCGDRVSPEC` with
//!   `BRDGGIFS`, as `ifconfig` does), and finds Thunderbolt IP ports by their
//!   IOKit ancestry. `crate::netif` turns those facts into lane interfaces.
//! - [`watch`] reads kernel network events from a `PF_SYSTEM` socket on a
//!   thread of its own. It only signals, after a debounce; whoever listens
//!   reads the table again.
//!
//! All public interfaces: no SystemConfiguration, no private framework. The
//! bridge request structures are not in the SDK, so they are declared here
//! from XNU's open `if_bridgevar.h`; the kernel checks the request length,
//! so a wrong layout is refused, never misread, and a bridge whose members
//! cannot be read is bindable by name only.

use std::collections::{BTreeMap, HashSet};
use std::ffi::{CStr, CString, c_char, c_int, c_ulong, c_void};
use std::io;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::Mutex;
use std::thread::JoinHandle;
use std::time::Instant;

use core_foundation::base::{CFType, TCFType};
use core_foundation::string::CFString;
use core_foundation_sys::base::{CFAllocatorRef, CFTypeRef};
use core_foundation_sys::string::CFStringRef;

use crate::netif::{self, Debounce, Functional, Interface, Raw};

/// `_IOWR('i', 173, struct ifreq)`.
const SIOCGIFFUNCTIONALTYPE: c_ulong = 0xc020_69ad;
/// `_IOWR('i', 56, struct ifmediareq)`.
const SIOCGIFMEDIA: c_ulong = 0xc02c_6938;
/// `_IOWR('i', 123, struct ifdrv)`.
const SIOCGDRVSPEC: c_ulong = 0xc028_697b;
/// `_IOW('e', 2, struct kev_request)`.
const SIOCSKEVFILT: c_ulong = 0x800c_6502;
/// The bridge driver's "list members" command.
const BRDGGIFS: c_ulong = 6;
/// `struct ifbreq`: a 16-byte member name first, 80 bytes in all.
const IFBREQ_SIZE: usize = 80;
const IFM_AVALID: c_int = 0x1;
const IFM_ACTIVE: c_int = 0x2;

/// `struct ifreq` with the `u32` arm of its union (32 bytes).
#[allow(dead_code)]
#[repr(C)]
struct IfReq {
    name: [c_char; 16],
    value: u32,
    rest: [u8; 12],
}

/// `struct ifmediareq` (`#pragma pack(4)`). Laid out for the kernel; only
/// the status is read.
#[allow(dead_code)]
#[repr(C, packed(4))]
struct IfMediaReq {
    name: [c_char; 16],
    current: c_int,
    mask: c_int,
    status: c_int,
    active: c_int,
    count: c_int,
    list: *mut c_int,
}

/// `struct ifdrv` (`#pragma pack(4)`).
#[allow(dead_code)]
#[repr(C, packed(4))]
struct IfDrv {
    name: [c_char; 16],
    command: c_ulong,
    length: usize,
    data: *mut c_void,
}

/// `struct ifbifconf` as a 64-bit process passes it (`ifbifconf64`, under
/// `#pragma pack(4)` in XNU).
#[allow(dead_code)]
#[repr(C, packed(4))]
struct IfbIfConfPacked {
    length: u32,
    buffer: *mut c_void,
}

/// The same with natural alignment, tried only when the kernel refuses the
/// packed one by its length.
#[allow(dead_code)]
#[repr(C)]
struct IfbIfConfNatural {
    length: u32,
    buffer: *mut c_void,
}

/// `struct kev_request`.
#[allow(dead_code)]
#[repr(C)]
struct KevRequest {
    vendor: u32,
    class: u32,
    subclass: u32,
}

/// The length an ioctl request encodes (`IOCPARM_LEN`).
const fn ioc_len(request: c_ulong) -> usize {
    ((request >> 16) & 0x1fff) as usize
}
const _: () = assert!(size_of::<IfReq>() == ioc_len(SIOCGIFFUNCTIONALTYPE));
const _: () = assert!(size_of::<IfMediaReq>() == ioc_len(SIOCGIFMEDIA));
const _: () = assert!(size_of::<IfDrv>() == ioc_len(SIOCGDRVSPEC));
const _: () = assert!(size_of::<KevRequest>() == ioc_len(SIOCSKEVFILT));
const _: () = assert!(size_of::<IfbIfConfPacked>() == 12);

type IoObject = u32;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingServices(
        main_port: u32,
        matching: *mut c_void,
        existing: *mut IoObject,
    ) -> c_int;
    fn IOIteratorNext(iterator: IoObject) -> IoObject;
    fn IOObjectRelease(object: IoObject) -> c_int;
    fn IORegistryEntryGetParentEntry(
        entry: IoObject,
        plane: *const c_char,
        parent: *mut IoObject,
    ) -> c_int;
    fn IOObjectConformsTo(object: IoObject, class_name: *const c_char) -> u32;
    fn IOObjectGetClass(object: IoObject, class_name: *mut c_char) -> c_int;
    fn IORegistryEntryCreateCFProperty(
        entry: IoObject,
        key: CFStringRef,
        allocator: CFAllocatorRef,
        options: u32,
    ) -> CFTypeRef;
}

/// Every interface this Mac has, classified. A table that cannot be read
/// reads as no interfaces.
pub fn read() -> Vec<Interface> {
    let mut raws = match raw_interfaces() {
        Ok(raws) => raws,
        Err(error) => {
            log::debug!("interface table: {error}");
            return Vec::new();
        }
    };
    let ports = thunderbolt_ports_cached(&raws);
    let socket = unsafe { libc::socket(libc::AF_INET, libc::SOCK_DGRAM, 0) };
    let socket = (socket >= 0).then(|| unsafe { OwnedFd::from_raw_fd(socket) });
    for raw in &mut raws {
        raw.thunderbolt_port = ports.contains(&raw.name);
        if raw.index == 0 {
            raw.index = index_of(&raw.name);
        }
        let Some(socket) = &socket else { continue };
        let fd = socket.as_raw_fd();
        raw.functional = functional(fd, &raw.name);
        raw.media_active = media_active(fd, &raw.name);
        if raw.if_type == netif::IFT_BRIDGE {
            raw.members = bridge_members(fd, &raw.name);
        }
    }
    netif::classify(&raws)
}

/// Flags, index, type and addresses, one record per interface name.
fn raw_interfaces() -> io::Result<Vec<Raw>> {
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut by_name: BTreeMap<String, Raw> = BTreeMap::new();
    let mut cursor = head;
    while !cursor.is_null() {
        let entry = unsafe { &*cursor };
        cursor = entry.ifa_next;
        if entry.ifa_name.is_null() {
            continue;
        }
        let name = unsafe { CStr::from_ptr(entry.ifa_name) }
            .to_string_lossy()
            .into_owned();
        let raw = by_name.entry(name.clone()).or_insert_with(|| Raw {
            name,
            ..Default::default()
        });
        raw.flags = entry.ifa_flags;
        if entry.ifa_addr.is_null() {
            continue;
        }
        let family = c_int::from(unsafe { (*entry.ifa_addr).sa_family });
        match family {
            libc::AF_LINK => {
                // sockaddr_dl: sdl_len, sdl_family, then the u16 index.
                let index = unsafe {
                    entry
                        .ifa_addr
                        .cast::<u8>()
                        .add(2)
                        .cast::<u16>()
                        .read_unaligned()
                };
                raw.index = u32::from(index);
                if !entry.ifa_data.is_null() {
                    // if_data starts with ifi_type.
                    raw.if_type = unsafe { entry.ifa_data.cast::<u8>().read() };
                }
            }
            libc::AF_INET => {
                let address =
                    unsafe { entry.ifa_addr.cast::<libc::sockaddr_in>().read_unaligned() };
                raw.v4
                    .push(Ipv4Addr::from(u32::from_be(address.sin_addr.s_addr)));
            }
            libc::AF_INET6 => {
                let address =
                    unsafe { entry.ifa_addr.cast::<libc::sockaddr_in6>().read_unaligned() };
                let address = Ipv6Addr::from(address.sin6_addr.s6_addr);
                if netif::is_link_local(&address) {
                    raw.v6_link_local
                        .push(netif::without_embedded_scope(address));
                }
            }
            _ => {}
        }
    }
    unsafe { libc::freeifaddrs(head) };
    Ok(by_name.into_values().collect())
}

fn index_of(name: &str) -> u32 {
    CString::new(name).map_or(0, |name| unsafe { libc::if_nametoindex(name.as_ptr()) })
}

/// The name as an `IFNAMSIZ` field, when it fits.
fn name_field(name: &str) -> Option<[c_char; 16]> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() >= 16 || bytes.contains(&0) {
        return None;
    }
    let mut field: [c_char; 16] = [0; 16];
    for (slot, byte) in field.iter_mut().zip(bytes) {
        *slot = *byte as c_char;
    }
    Some(field)
}

fn functional(socket: c_int, name: &str) -> Functional {
    let Some(name) = name_field(name) else {
        return Functional::Unknown;
    };
    let mut request = IfReq {
        name,
        value: 0,
        rest: [0; 12],
    };
    if unsafe { libc::ioctl(socket, SIOCGIFFUNCTIONALTYPE, &raw mut request) } != 0 {
        return Functional::Unknown;
    }
    Functional::from_raw(request.value)
}

/// `Some(active)` when the interface reports a valid media status.
fn media_active(socket: c_int, name: &str) -> Option<bool> {
    let mut request = IfMediaReq {
        name: name_field(name)?,
        current: 0,
        mask: 0,
        status: 0,
        active: 0,
        count: 0,
        list: std::ptr::null_mut(),
    };
    if unsafe { libc::ioctl(socket, SIOCGIFMEDIA, &raw mut request) } != 0 {
        return None;
    }
    let status = request.status;
    (status & IFM_AVALID != 0).then_some(status & IFM_ACTIVE != 0)
}

/// A bridge's members, or `None` when the bridge does not say.
fn bridge_members(socket: c_int, name: &str) -> Option<Vec<String>> {
    let name = name_field(name)?;
    let mut capacity = 16;
    loop {
        let mut buffer = vec![0u8; capacity * IFBREQ_SIZE];
        let length = members_request(socket, name, &mut buffer)?;
        // A full buffer may have been cut short: ask again with more room,
        // as ifconfig does, up to a bound no real bridge reaches.
        if length + IFBREQ_SIZE <= buffer.len() || capacity >= 1024 {
            return parse_members(&buffer[..length]);
        }
        capacity *= 4;
    }
}

/// One `BRDGGIFS` call; the length the kernel filled in.
fn members_request(socket: c_int, name: [c_char; 16], buffer: &mut [u8]) -> Option<usize> {
    let room = u32::try_from(buffer.len()).ok()?;
    let mut packed = IfbIfConfPacked {
        length: room,
        buffer: buffer.as_mut_ptr().cast(),
    };
    let mut request = IfDrv {
        name,
        command: BRDGGIFS,
        length: size_of::<IfbIfConfPacked>(),
        data: (&raw mut packed).cast(),
    };
    if unsafe { libc::ioctl(socket, SIOCGDRVSPEC, &raw mut request) } == 0 {
        let length = packed.length;
        return Some((length as usize).min(buffer.len()));
    }
    let mut natural = IfbIfConfNatural {
        length: room,
        buffer: buffer.as_mut_ptr().cast(),
    };
    let mut request = IfDrv {
        name,
        command: BRDGGIFS,
        length: size_of::<IfbIfConfNatural>(),
        data: (&raw mut natural).cast(),
    };
    if unsafe { libc::ioctl(socket, SIOCGDRVSPEC, &raw mut request) } == 0 {
        return Some((natural.length as usize).min(buffer.len()));
    }
    None
}

/// Member names from `ifbreq` records; any record that is not a plain
/// terminated BSD name makes the whole answer unusable.
fn parse_members(bytes: &[u8]) -> Option<Vec<String>> {
    let records = bytes.chunks_exact(IFBREQ_SIZE);
    if !records.remainder().is_empty() {
        return None;
    }
    records
        .map(|record| {
            let field = &record[..16];
            let end = field.iter().position(|b| *b == 0)?;
            let name = std::str::from_utf8(&field[..end]).ok()?;
            (!name.is_empty() && name.bytes().all(|b| b.is_ascii_alphanumeric()))
                .then(|| name.to_string())
        })
        .collect()
}

/// Thunderbolt-ness never changes while an interface exists, so IOKit is
/// asked again only when the set of interfaces changes.
type PortCache = (Vec<(String, u32)>, HashSet<String>);
static PORTS: Mutex<Option<PortCache>> = Mutex::new(None);

fn thunderbolt_ports_cached(raws: &[Raw]) -> HashSet<String> {
    let key: Vec<(String, u32)> = raws.iter().map(|r| (r.name.clone(), r.index)).collect();
    let mut cache = PORTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((known, ports)) = cache.as_ref()
        && *known == key
    {
        return ports.clone();
    }
    let ports = thunderbolt_ports();
    *cache = Some((key, ports.clone()));
    ports
}

/// BSD names of the Ethernet interfaces with an `AppleThunderboltIPPort`
/// among their IOKit providers.
fn thunderbolt_ports() -> HashSet<String> {
    let mut ports = HashSet::new();
    let matching = unsafe { IOServiceMatching(c"IOEthernetInterface".as_ptr()) };
    if matching.is_null() {
        return ports;
    }
    let mut iterator: IoObject = 0;
    // Consumes the matching dictionary. Port 0 is kIOMainPortDefault.
    if unsafe { IOServiceGetMatchingServices(0, matching, &mut iterator) } != 0 {
        return ports;
    }
    loop {
        let service = unsafe { IOIteratorNext(iterator) };
        if service == 0 {
            break;
        }
        if let Some(name) = bsd_name(service)
            && thunderbolt_ancestor(service)
        {
            ports.insert(name);
        }
        unsafe { IOObjectRelease(service) };
    }
    unsafe { IOObjectRelease(iterator) };
    ports
}

fn bsd_name(service: IoObject) -> Option<String> {
    let key = CFString::from_static_string("BSD Name");
    let value = unsafe {
        IORegistryEntryCreateCFProperty(service, key.as_concrete_TypeRef(), std::ptr::null(), 0)
    };
    if value.is_null() {
        return None;
    }
    let value = unsafe { CFType::wrap_under_create_rule(value) };
    value.downcast::<CFString>().map(|name| name.to_string())
}

/// Walks up the service plane a bounded number of steps.
fn thunderbolt_ancestor(service: IoObject) -> bool {
    let mut current = service;
    let mut owned = false;
    let mut found = false;
    for _ in 0..8 {
        let mut parent: IoObject = 0;
        let status =
            unsafe { IORegistryEntryGetParentEntry(current, c"IOService".as_ptr(), &mut parent) };
        if owned {
            unsafe { IOObjectRelease(current) };
            owned = false;
        }
        if status != 0 || parent == 0 {
            break;
        }
        current = parent;
        owned = true;
        if thunderbolt_port(current) {
            found = true;
            break;
        }
    }
    if owned {
        unsafe { IOObjectRelease(current) };
    }
    found
}

fn thunderbolt_port(entry: IoObject) -> bool {
    if unsafe { IOObjectConformsTo(entry, c"AppleThunderboltIPPort".as_ptr()) } != 0 {
        return true;
    }
    let mut class: [c_char; 128] = [0; 128];
    // Bound first: a leading `unsafe { .. }` block would end the statement
    // there, and `&&` would start a new expression (a double borrow).
    let named = unsafe { IOObjectGetClass(entry, class.as_mut_ptr()) } == 0;
    named
        && unsafe { CStr::from_ptr(class.as_ptr()) }
            .to_bytes()
            .windows(13)
            .any(|window| window == b"ThunderboltIP")
}

/// What the watcher calls with the interfaces one debounced burst touched;
/// `false` stops the watcher (nobody listens any more).
pub type OnChange = Box<dyn FnMut(Vec<String>) -> bool + Send>;

/// A kernel network event thread. It stops when dropped, or when its
/// callback returns `false`.
pub struct Watcher {
    wake: Option<OwnedFd>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Watcher {
    fn drop(&mut self) {
        // Closing the write end wakes the thread's poll.
        drop(self.wake.take());
        if let Some(thread) = self.thread.take()
            && thread.thread().id() != std::thread::current().id()
        {
            let _ = thread.join();
        }
    }
}

/// Starts the watcher. `on_change` runs on the watcher's thread with the
/// interfaces one debounced burst touched; it must not block.
pub fn watch(on_change: OnChange) -> io::Result<Watcher> {
    let events = event_socket()?;
    let (wake_read, wake_write) = pipe()?;
    let thread = std::thread::Builder::new()
        .name("muster-netif".into())
        .spawn(move || run(events, wake_read, on_change))?;
    Ok(Watcher {
        wake: Some(wake_write),
        thread: Some(thread),
    })
}

fn event_socket() -> io::Result<OwnedFd> {
    let fd = unsafe { libc::socket(libc::PF_SYSTEM, libc::SOCK_RAW, libc::SYSPROTO_EVENT) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let socket = unsafe { OwnedFd::from_raw_fd(fd) };
    close_on_exec(fd)?;
    let filter = KevRequest {
        vendor: netif::KEV_VENDOR_APPLE,
        class: netif::KEV_NETWORK_CLASS,
        subclass: netif::KEV_ANY_SUBCLASS,
    };
    if unsafe { libc::ioctl(fd, SIOCSKEVFILT, &raw const filter) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(socket)
}

fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds: [c_int; 2] = [0; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let pair = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    close_on_exec(fds[0])?;
    close_on_exec(fds[1])?;
    Ok(pair)
}

fn close_on_exec(fd: c_int) -> io::Result<()> {
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn run(events: OwnedFd, wake: OwnedFd, mut on_change: OnChange) {
    let mut debounce = Debounce::default();
    let mut buffer = [0u8; 2048];
    loop {
        let timeout = match debounce.deadline() {
            Some(deadline) => deadline
                .saturating_duration_since(Instant::now())
                .as_millis()
                .clamp(1, 1000) as c_int,
            None => -1,
        };
        let mut fds = [
            libc::pollfd {
                fd: events.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
            libc::pollfd {
                fd: wake.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            },
        ];
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, timeout) };
        if ready < 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            log::warn!("network events: {error}");
            return;
        }
        if fds[1].revents != 0 {
            return;
        }
        if fds[0].revents & libc::POLLIN != 0 {
            let read = unsafe {
                libc::recv(
                    events.as_raw_fd(),
                    buffer.as_mut_ptr().cast(),
                    buffer.len(),
                    0,
                )
            };
            let now = Instant::now();
            if read > 0 {
                for event in netif::decode_events(&buffer[..read as usize]) {
                    debounce.note(now, &event.interface);
                }
            } else if read < 0 {
                let error = io::Error::last_os_error();
                match error.kind() {
                    io::ErrorKind::Interrupted | io::ErrorKind::WouldBlock => {}
                    // Events were lost (a full socket buffer): whoever
                    // listens re-reads the whole table.
                    _ if error.raw_os_error() == Some(libc::ENOBUFS) => debounce.note(now, ""),
                    _ => {
                        log::warn!("network events: {error}");
                        return;
                    }
                }
            } else {
                return;
            }
        } else if fds[0].revents != 0 {
            log::warn!("network events socket closed");
            return;
        }
        if let Some(touched) = debounce.take_due(Instant::now())
            && !on_change(touched)
        {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(name: &[u8]) -> Vec<u8> {
        let mut record = vec![0u8; IFBREQ_SIZE];
        record[..name.len()].copy_from_slice(name);
        record
    }

    #[test]
    fn member_records_parse_only_when_whole_and_terminated() {
        let mut two = record(b"en1");
        two.extend(record(b"en2"));
        assert_eq!(
            parse_members(&two),
            Some(vec!["en1".to_string(), "en2".to_string()])
        );
        assert_eq!(parse_members(&[]), Some(Vec::new()));
        assert_eq!(parse_members(&two[..IFBREQ_SIZE + 1]), None);
        assert_eq!(parse_members(&record(&[b'e'; 16])), None);
        assert_eq!(parse_members(&record(b"e n1")), None);
        assert_eq!(parse_members(&record(b"")), None);
    }

    #[test]
    fn this_macs_table_has_no_loopback_or_tunnel_and_every_index() {
        let interfaces = read();
        for interface in &interfaces {
            assert_ne!(interface.name, "lo0");
            assert!(!interface.name.starts_with("utun"), "{}", interface.name);
            assert_ne!(interface.index, 0, "{}", interface.name);
        }
    }

    #[test]
    fn the_watcher_starts_and_stops() {
        let watcher = watch(Box::new(|_| true)).expect("kernel event socket");
        let started = Instant::now();
        drop(watcher);
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }
}
