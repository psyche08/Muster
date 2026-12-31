//! Check a retained Moonlight child's own IPv4 sockets. A cached descriptor
//! number is only a hint. Reopen it through the process handle and check its
//! current transport and address on every delivery, even after fd reuse.
use std::{
    fs,
    net::{SocketAddr, SocketAddrV4, TcpStream, UdpSocket},
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    sync::atomic::{AtomicI32, Ordering},
};

fn process(pid: u32) -> Option<OwnedFd> {
    // SAFETY: pidfd_open takes a positive pid and flags, no user pointers.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0u32) };
    // SAFETY: a successful syscall transfers ownership of the new pidfd.
    (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd as i32) })
}

fn duplicate(process: &OwnedFd, fd: i32) -> Option<OwnedFd> {
    // SAFETY: the pidfd is borrowed until this call completes. The kernel
    // validates the descriptor and enforces access to the retained process.
    let copy = unsafe { libc::syscall(libc::SYS_pidfd_getfd, process.as_raw_fd(), fd, 0u32) };
    // SAFETY: a successful call returns a new, independently owned descriptor.
    (copy >= 0).then(|| unsafe { OwnedFd::from_raw_fd(copy as i32) })
}

/// Reject kernels and sandboxes without descriptor checks before connecting.
pub fn available() -> bool {
    let Some(handle) = process(std::process::id()) else {
        return false;
    };
    duplicate(&handle, handle.as_raw_fd()).is_some() && fs::read_dir("/proc/self/fd").is_ok()
}

fn matches(process: &OwnedFd, fd: i32, addr: SocketAddrV4, tcp: bool) -> bool {
    let Some(copy) = duplicate(process, fd) else {
        return false;
    };
    let mut kind: libc::c_int = 0;
    let mut len = size_of_val(&kind) as libc::socklen_t;
    // SAFETY: both outputs are writable and len gives the exact storage size.
    let result = unsafe {
        libc::getsockopt(
            copy.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_TYPE,
            (&raw mut kind).cast(),
            &mut len,
        )
    };
    if result != 0
        || kind
            != if tcp {
                libc::SOCK_STREAM
            } else {
                libc::SOCK_DGRAM
            }
    {
        return false;
    }
    let local = if tcp {
        TcpStream::from(copy).local_addr()
    } else {
        UdpSocket::from(copy).local_addr()
    };
    matches!(local, Ok(SocketAddr::V4(local)) if local.port() == addr.port()
        && (local.ip() == addr.ip() || local.ip().is_unspecified()))
}

pub fn owned(pid: u32, addr: SocketAddrV4, tcp: bool) -> bool {
    if pid == 0 || !addr.ip().is_loopback() || addr.port() == 0 {
        return false;
    }
    let Some(handle) = process(pid) else {
        return false;
    };
    static RECENT: [AtomicI32; 64] = [const { AtomicI32::new(-1) }; 64];
    let slot = &RECENT[usize::from(addr.port()) % RECENT.len()];
    let last = slot.load(Ordering::Relaxed);
    if last >= 0 && matches(&handle, last, addr, tcp) {
        return true;
    }
    let Ok(files) = fs::read_dir(format!("/proc/{pid}/fd")) else {
        return false;
    };
    for entry in files.flatten() {
        if let Some(fd) = entry
            .file_name()
            .to_str()
            .and_then(|s| s.parse::<i32>().ok())
            && fd != last
            && matches(&handle, fd, addr, tcp)
        {
            slot.store(fd, Ordering::Relaxed);
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::Ipv4Addr;

    #[test]
    fn only_the_retained_childs_socket_matches() {
        use std::process::{Command, Stdio};
        let bind = || UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address =
            |s: &UdpSocket| SocketAddrV4::new(Ipv4Addr::LOCALHOST, s.local_addr().unwrap().port());
        let ours = bind();
        let theirs = bind();
        let peer = address(&theirs);
        // The child holds a single inherited socket until the pipe closes.
        // No bytes are sent through either socket.
        let mut child = Command::new("/bin/cat")
            .stdin(Stdio::piped())
            .stdout(Stdio::from(OwnedFd::from(theirs)))
            .spawn()
            .unwrap();
        let pid = child.id();
        let accepted = owned(pid, peer, false);
        let wrong_owner = owned(pid, address(&ours), false);
        let wrong_type = owned(pid, peer, true);
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
        assert!(accepted);
        assert!(!wrong_owner && !wrong_type);
        assert!(!owned(pid, peer, false));
    }

    #[test]
    fn ownership_is_lost_when_the_socket_closes() {
        assert!(available());
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).unwrap();
        let address = SocketAddrV4::new(Ipv4Addr::LOCALHOST, socket.local_addr().unwrap().port());
        let pid = std::process::id();
        assert!(owned(pid, address, false));
        assert!(!owned(pid, address, true));
        assert!(!owned(
            pid,
            SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, address.port()),
            false
        ));
        drop(socket);
        assert!(!owned(pid, address, false));
    }
}
