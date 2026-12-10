//! A lane's UDP socket (ADR 0452).
//!
//! On macOS one dual-stack socket on `[::]:0` per lane interface, bound to
//! that interface with `IPV6_BOUND_IF` and `IP_BOUND_IF`: every send leaves
//! through it whatever the routing table prefers, both directions of a lane
//! use the one interface, and a link-local or 169.254 peer is reached on the
//! interface whose scoped route holds it. Quinn's sends name no interface
//! (`ipi_ifindex` 0), so the binding stays in force.
//!
//! Elsewhere there are no lanes, except an interface whose addresses are all
//! loopback when loopback is allowed: tests bind it on 127.0.0.1.

use std::io;
use std::net::{SocketAddr, SocketAddrV6, UdpSocket};

use super::LocalInterface;

/// The socket for `interface`, and a second handle on the same socket for
/// the probe send quinn never reports errors of.
pub(super) fn bind(
    interface: &LocalInterface,
    allow_loopback: bool,
) -> io::Result<(UdpSocket, UdpSocket)> {
    let socket = if allow_loopback && interface.loopback_only() {
        let socket = UdpSocket::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
        socket.set_nonblocking(true)?;
        socket
    } else {
        bound(interface.index)?
    };
    let probe = socket.try_clone()?;
    Ok((socket, probe))
}

#[cfg(target_os = "macos")]
fn bound(index: u32) -> io::Result<UdpSocket> {
    use std::ffi::c_int;
    use std::os::fd::FromRawFd;

    fn set(fd: c_int, level: c_int, name: c_int, value: c_int) -> io::Result<()> {
        let status = unsafe {
            libc::setsockopt(
                fd,
                level,
                name,
                (&raw const value).cast(),
                size_of::<c_int>() as libc::socklen_t,
            )
        };
        if status == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }

    let index = c_int::try_from(index)
        .ok()
        .filter(|index| *index > 0)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "no interface index"))?;
    let fd = unsafe { libc::socket(libc::AF_INET6, libc::SOCK_DGRAM, libc::IPPROTO_UDP) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // Owns the descriptor from here: an early return closes it.
    let socket = unsafe { UdpSocket::from_raw_fd(fd) };
    if unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) } == -1 {
        return Err(io::Error::last_os_error());
    }
    set(fd, libc::IPPROTO_IPV6, libc::IPV6_V6ONLY, 0)?;
    set(fd, libc::IPPROTO_IPV6, libc::IPV6_BOUND_IF, index)?;
    // Both options set the socket's one bound interface. Should the IPv4
    // one be refused on an IPv6 socket, the IPv6 one already holds.
    if let Err(error) = set(fd, libc::IPPROTO_IP, libc::IP_BOUND_IF, index) {
        log::debug!("lane socket: IP_BOUND_IF on a dual-stack socket: {error}");
    }
    let mut any: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
    any.sin6_len = size_of::<libc::sockaddr_in6>() as u8;
    any.sin6_family = libc::AF_INET6 as libc::sa_family_t;
    let status = unsafe {
        libc::bind(
            fd,
            (&raw const any).cast(),
            size_of::<libc::sockaddr_in6>() as libc::socklen_t,
        )
    };
    if status != 0 {
        return Err(io::Error::last_os_error());
    }
    socket.set_nonblocking(true)?;
    Ok(socket)
}

#[cfg(not(target_os = "macos"))]
fn bound(_index: u32) -> io::Result<UdpSocket> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "desk lanes are bound to an interface on macOS only",
    ))
}

/// The send error a probe met, if any. Quinn drops its own send errors, so
/// before each attempt one datagram (a byte no QUIC endpoint accepts) goes
/// out on the lane's socket to the first target.
pub(super) fn probe(probe: &UdpSocket, target: SocketAddr) -> Option<io::Error> {
    match probe.send_to(&[0], for_socket(probe, target)) {
        Ok(_) => None,
        Err(error) if error.kind() == io::ErrorKind::WouldBlock => None,
        Err(error) => Some(error),
    }
}

/// An IPv4 target as a dual-stack socket takes it (v4-mapped); macOS
/// refuses an IPv4 address on an IPv6 socket. Quinn maps its own.
fn for_socket(socket: &UdpSocket, target: SocketAddr) -> SocketAddr {
    match (socket.local_addr(), target) {
        (Ok(SocketAddr::V6(_)), SocketAddr::V4(v4)) => {
            SocketAddr::V6(SocketAddrV6::new(v4.ip().to_ipv6_mapped(), v4.port(), 0, 0))
        }
        _ => target,
    }
}

/// `EHOSTUNREACH` on a send from an interface that is up and holds an
/// address of the target's family: the system refused it (macOS Local
/// Network privacy), not the network.
pub(super) fn refused_by_system(error: &io::Error) -> bool {
    #[cfg(target_os = "macos")]
    {
        error.raw_os_error() == Some(libc::EHOSTUNREACH)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = error;
        false
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    fn lo0() -> u32 {
        let name = std::ffi::CString::new("lo0").unwrap();
        unsafe { libc::if_nametoindex(name.as_ptr()) }
    }

    /// A socket bound to lo0 reaches both ::1 and 127.0.0.1 (as a v4-mapped
    /// send) on its own interface. Both are on lo0, so this does not show
    /// that the binding pins v4-mapped sends: the next test does.
    #[test]
    fn a_dual_stack_socket_bound_to_lo0_reaches_both_families() {
        let socket = bound(lo0()).unwrap();
        let port = socket.local_addr().unwrap().port();
        socket.set_nonblocking(false).unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        for target in [
            SocketAddr::from((std::net::Ipv6Addr::LOCALHOST, port)),
            SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port)),
        ] {
            socket
                .send_to(b"lane", for_socket(&socket, target))
                .unwrap();
            let mut buffer = [0u8; 8];
            let (n, _) = socket.recv_from(&mut buffer).unwrap();
            assert_eq!(&buffer[..n], b"lane", "{target}");
        }
    }

    /// Decides one endpoint or two (ADR 0452): a v4-mapped send from a
    /// socket bound to lo0, to an address only another interface routes,
    /// fails, so the binding pins IPv4 too; and the probe reports the error
    /// instead of dropping it. Skipped on a host with no route to the
    /// address at all, where the failure would show nothing.
    #[test]
    fn a_send_pinned_to_the_wrong_interface_is_reported() {
        assert!(bound(0).is_err());
        assert!(bound(u32::MAX).is_err());
        let target: SocketAddr = "192.0.2.1:9".parse().unwrap();
        let unbound = UdpSocket::bind((std::net::Ipv6Addr::UNSPECIFIED, 0)).unwrap();
        if let Err(error) = unbound.send_to(&[0], for_socket(&unbound, target)) {
            eprintln!("skipped: no route to {target} from an unbound socket ({error})");
            return;
        }
        let socket = bound(lo0()).unwrap();
        let error = probe(&socket, target);
        assert!(
            error.is_some(),
            "a v4-mapped send left lo0 for an address it cannot reach"
        );
    }
}
