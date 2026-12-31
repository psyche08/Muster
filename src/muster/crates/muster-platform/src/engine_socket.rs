//! Operating-system socket ownership for a known, still-owned child process.
//! The caller retains the process handle and checks liveness until teardown.
#[cfg(any(test, windows, target_os = "macos"))]
use std::net::SocketAddrV4;

#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
mod linux;
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub use linux::{available, owned};

#[cfg(target_os = "macos")]
pub fn owned(pid: u32, addr: SocketAddrV4, tcp: bool) -> bool {
    unsafe extern "C" {
        fn muster_owns_engine_socket(pid: i32, port: u16, tcp: bool) -> bool;
    }
    addr.ip().is_loopback()
        && i32::try_from(pid)
            .is_ok_and(|pid| unsafe { muster_owns_engine_socket(pid, addr.port(), tcp) })
}

#[cfg(windows)]
pub fn owned(pid: u32, addr: SocketAddrV4, tcp: bool) -> bool {
    use windows_sys::Win32::{
        Foundation::{ERROR_INSUFFICIENT_BUFFER, NO_ERROR},
        NetworkManagement::IpHelper::*,
        Networking::WinSock::AF_INET,
    };
    if pid == 0 || !addr.ip().is_loopback() {
        return false;
    }
    let table = |ptr, size: &mut u32| unsafe {
        if tcp {
            GetExtendedTcpTable(ptr, size, 0, AF_INET.into(), TCP_TABLE_OWNER_PID_ALL, 0)
        } else {
            GetExtendedUdpTable(ptr, size, 0, AF_INET.into(), UDP_TABLE_OWNER_PID, 0)
        }
    };
    let mut size = 0;
    if table(std::ptr::null_mut(), &mut size) != ERROR_INSUFFICIENT_BUFFER {
        return false;
    }
    for _ in 0..2 {
        if !(4..=16 * 1024 * 1024).contains(&size) {
            return false;
        }
        let mut words = vec![0u32; (size as usize).div_ceil(4)];
        match table(words.as_mut_ptr().cast(), &mut size) {
            ERROR_INSUFFICIENT_BUFFER => continue,
            NO_ERROR => {}
            _ => return false,
        }
        return table_owns(pid, addr, tcp, &words);
    }
    false
}

#[cfg(windows)]
fn table_owns(pid: u32, addr: SocketAddrV4, tcp: bool, words: &[u32]) -> bool {
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    let row_words = if tcp {
        size_of::<MIB_TCPROW_OWNER_PID>()
    } else {
        size_of::<MIB_UDPROW_OWNER_PID>()
    } / 4;
    let Some((&count, rows)) = words.split_first() else {
        return false;
    };
    let count = count as usize;
    if count > rows.len() / row_words {
        return false;
    }
    let mut found = false;
    for row in rows.chunks_exact(row_words).take(count) {
        // TIME_WAIT describes a closed connection and has no live socket to own.
        if tcp && row[0] == MIB_TCP_STATE_TIME_WAIT as u32 {
            continue;
        }
        let (local, port, owner) = if tcp {
            (row[1], row[2], row[5])
        } else {
            (row[0], row[1], row[2])
        };
        if u16::from_be(port as u16) == addr.port()
            && (local == 0 || local.to_ne_bytes() == addr.ip().octets())
        {
            if owner != pid {
                return false;
            }
            found = true;
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, TcpListener, UdpSocket};

    #[cfg(windows)]
    #[test]
    fn closed_connections_neither_grant_nor_veto_ownership() {
        use windows_sys::Win32::NetworkManagement::IpHelper::{
            MIB_TCP_STATE_LISTEN, MIB_TCP_STATE_TIME_WAIT,
        };
        let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 55000);
        let local = u32::from_ne_bytes(addr.ip().octets());
        let port = u32::from(addr.port().to_be());
        let live = [MIB_TCP_STATE_LISTEN as u32, local, port, 0, 0, 7];
        let stale = [MIB_TCP_STATE_TIME_WAIT as u32, local, port, local, 123, 0];
        let owns = |rows: &[[u32; 6]]| {
            let mut table = vec![rows.len() as u32];
            table.extend(rows.iter().flatten().copied());
            table_owns(7, addr, true, &table)
        };
        assert!(owns(&[live, stale]));
        assert!(owns(&[stale, live]));
        assert!(!owns(&[stale]));
        let mut old = stale;
        old[5] = 7;
        assert!(!owns(&[old]));
        let mut foreign = live;
        foreign[1] = 0;
        foreign[5] = 9;
        assert!(!owns(&[stale, live, foreign]));
    }

    #[test]
    fn checks_kernel_owners_for_loopback_tcp_and_udp() {
        let tcp = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let udp = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        for (addr, is_tcp) in [
            (tcp.local_addr().unwrap(), true),
            (udp.local_addr().unwrap(), false),
        ] {
            let std::net::SocketAddr::V4(addr) = addr else {
                unreachable!()
            };
            assert!(owned(std::process::id(), addr, is_tcp));
            assert!(!owned(0, addr, is_tcp));
        }
    }
}
