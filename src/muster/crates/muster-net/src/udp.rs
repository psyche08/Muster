//! What a UDP socket's errors mean. Winsock has its own codes, `libc`'s are
//! the C runtime's there, and it reports more on receive than Unix does.

use std::io;

#[cfg(unix)]
pub(crate) use libc::{EBADF, EMSGSIZE, ENOTCONN, ENOTSOCK};
#[cfg(all(test, unix))]
pub(crate) use libc::{EHOSTUNREACH, EWOULDBLOCK};
#[cfg(windows)]
use windows_sys::Win32::Networking::WinSock as winsock;
#[cfg(windows)]
pub(crate) use winsock::{
    WSAEBADF as EBADF, WSAEMSGSIZE as EMSGSIZE, WSAENOTCONN as ENOTCONN, WSAENOTSOCK as ENOTSOCK,
};
#[cfg(all(test, windows))]
pub(crate) use winsock::{WSAEHOSTUNREACH as EHOSTUNREACH, WSAEWOULDBLOCK as EWOULDBLOCK};

/// Whether a receive error is the fate of one datagram, so the socket can be
/// read again. Windows fails a receive when an earlier datagram drew an ICMP
/// "port unreachable" or "time exceeded", from any destination of the socket,
/// and when an incoming datagram is longer than the buffer. Unix cuts the
/// long one and says nothing of the others on an unconnected socket.
#[cfg(windows)]
pub fn one_datagram_failed(error: &io::Error) -> bool {
    matches!(
        error.raw_os_error(),
        Some(winsock::WSAECONNRESET | winsock::WSAENETRESET | winsock::WSAEMSGSIZE)
    )
}

#[cfg(not(windows))]
pub fn one_datagram_failed(_error: &io::Error) -> bool {
    false
}
