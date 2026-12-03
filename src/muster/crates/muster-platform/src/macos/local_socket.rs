//! Two facts about a Unix socket an app serves on this Mac and the file
//! that names it, for a daemon that must know who it is talking to before
//! it writes anything.

use std::os::unix::net::UnixStream;
use std::path::Path;

/// The pid of the process at the other end of a connected Unix socket.
pub fn peer_pid(stream: &UnixStream) -> Option<u32> {
    use std::os::fd::AsRawFd;
    let mut pid: libc::pid_t = 0;
    let mut len = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: a connected socket and an out-parameter of the size passed.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            (&mut pid as *mut libc::pid_t).cast(),
            &mut len,
        )
    };
    (rc == 0 && pid > 0).then_some(pid as u32)
}

/// Whether `path` is a regular file, not a link to one, that the current
/// user owns and nobody else can read or write.
pub fn private_file(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return false;
    };
    // SAFETY: geteuid reads the calling process's effective user id.
    meta.is_file() && meta.uid() == unsafe { libc::geteuid() } && meta.mode() & 0o077 == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn a_socket_pair_names_this_process() {
        let (left, _right) = UnixStream::pair().unwrap();
        assert_eq!(peer_pid(&left), Some(std::process::id()));
    }

    #[test]
    fn only_an_owner_only_regular_file_is_private() {
        let dir = std::env::temp_dir().join(format!("muster-private-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("runtime.json");
        std::fs::write(&file, b"{}").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(private_file(&file));
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!private_file(&file));
        let link = dir.join("link.json");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::os::unix::fs::symlink(&file, &link).unwrap();
        assert!(!private_file(&link));
        assert!(!private_file(&dir));
        assert!(!private_file(&dir.join("absent")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
