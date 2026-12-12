//! Private same-build local Claude permission hook. The helper is a transient
//! mode of the signed daemon executable and never initializes daemon state.
use muster_agent::claude_peer::callback::{LIMIT, WAIT};
use muster_platform::macos::{codesign, local_socket};
use std::{
    io::{self, BufRead, Read, Write},
    os::unix::{
        fs::{FileTypeExt, MetadataExt, PermissionsExt},
        net::UnixStream,
    },
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use tokio::io::{AsyncBufReadExt, AsyncReadExt};

const SOCKET: &str = "claude-callback.sock";

/// No stdout on failure leaves Claude in charge of the request.
pub fn command() -> Option<()> {
    let mut input = Vec::new();
    io::stdin()
        .lock()
        .take((LIMIT + 1) as u64)
        .read_to_end(&mut input)
        .ok()?;
    if input.len() > LIMIT {
        return None;
    }
    let raw: serde_json::Value = serde_json::from_slice(&input).ok()?;
    if raw["hook_event_name"] != "PermissionRequest" {
        return None;
    }
    // A user-level hook can also be launched from an unrelated CLI.
    // Keep those requests out of the desktop daemon entirely.
    codesign::claude_callback_worker(std::process::id())?;
    let mut stream = UnixStream::connect(muster_paths::state_dir()?.join(SOCKET)).ok()?;
    let pid = local_socket::peer_pid(&stream)?;
    if !codesign::same_muster_image(pid) || !same_user(&stream) {
        return None;
    }
    stream
        .set_write_timeout(Some(Duration::from_secs(2)))
        .ok()?;
    stream
        .set_read_timeout(Some(WAIT + Duration::from_secs(5)))
        .ok()?;
    let mut frame = serde_json::to_vec(&raw).ok()?;
    frame.push(b'\n');
    if frame.len() > LIMIT {
        return None;
    }
    stream.write_all(&frame).ok()?;
    let mut reply = Vec::new();
    io::BufReader::new((&stream).take(LIMIT as u64))
        .read_until(b'\n', &mut reply)
        .ok()?;
    if reply.last() != Some(&b'\n') {
        return None;
    }
    let result: serde_json::Value = serde_json::from_slice(&reply).ok()?;
    if result["hookSpecificOutput"]["hookEventName"] != "PermissionRequest" {
        return None;
    }
    let mut out = io::stdout().lock();
    out.write_all(&reply).ok()?;
    out.flush().ok()?;
    stream.write_all(&[1]).ok()?;
    Some(())
}

fn same_user(stream: &UnixStream) -> bool {
    use std::os::fd::AsRawFd;
    let (mut uid, mut gid) = (0, 0);
    // SAFETY: a live Unix socket with valid output pointers.
    unsafe {
        libc::getpeereid(stream.as_raw_fd(), &mut uid, &mut gid) == 0 && uid == libc::geteuid()
    }
}

pub(crate) async fn listen(agent: Arc<muster_agent::AgentService>, dir: PathBuf) {
    let path = dir.join(SOCKET);
    if let Ok(m) = std::fs::symlink_metadata(&path) {
        // SAFETY: geteuid takes no arguments.
        if !m.file_type().is_socket()
            || m.uid() != unsafe { libc::geteuid() }
            || !matches!(
                UnixStream::connect(&path),Err(e) if e.kind()==io::ErrorKind::ConnectionRefused
            )
        {
            return;
        }
        if std::fs::remove_file(&path).is_err() {
            return;
        }
    }
    let Ok(listener) = tokio::net::UnixListener::bind(&path) else {
        log::warn!("Claude callback socket unavailable");
        return;
    };
    if std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).is_err() {
        return;
    }
    let permits = Arc::new(tokio::sync::Semaphore::new(16));
    while let Ok((stream, _)) = listener.accept().await {
        let Ok(permit) = permits.clone().try_acquire_owned() else {
            continue;
        };
        let agent = agent.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let Ok(socket) = stream.into_std() else {
                return;
            };
            let Some(pid) = local_socket::peer_pid(&socket) else {
                return;
            };
            if !same_user(&socket) || !codesign::same_muster_image(pid) {
                return;
            }
            let Ok(mut stream) = tokio::net::UnixStream::from_std(socket) else {
                return;
            };
            let mut frame = Vec::new();
            let mut reader = tokio::io::BufReader::new((&mut stream).take(LIMIT as u64));
            if !matches!(
                tokio::time::timeout(Duration::from_secs(3), reader.read_until(b'\n', &mut frame))
                    .await,
                Ok(Ok(_))
            ) || frame.last() != Some(&b'\n')
            {
                return;
            }
            let Ok(raw) = serde_json::from_slice(&frame) else {
                return;
            };
            agent
                .claude_callback(pid, stream, raw, codesign::claude_callback_worker)
                .await;
        });
    }
}
