//! A private stdio worker owns Win32's process-wide console association.
//! A cancelled or timed-out exchange discards the worker and never replays input.
use muster_platform::windows_terminal as os;
use muster_proto::{
    Message,
    v1::{self, TerminalFrame, TerminalSession, TerminalSessionList, request::Req},
};
use muster_terminal::{
    Error,
    windows_terminal::{Host, row},
};
use std::{
    fs::File,
    io::{self, Read, Write},
    os::windows::io::{AsHandle, AsRawHandle},
    path::PathBuf,
    process::Stdio,
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, Command},
    sync::Mutex,
};
use windows_sys::Win32::System::{Pipes::GetNamedPipeClientProcessId, Threading::DETACHED_PROCESS};

const MAX_PACKET: usize = 8 << 20;

// Listing the user's registrations doesn't boot a distro, prompt for a WSL
// install, or depend on the console encoding of a localized wsl.exe.
fn registrations() -> Vec<(String, String)> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    if !muster_terminal::pty::PtyService::wsl_exe().is_file() {
        return Vec::new();
    }
    let Ok(lxss) = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Lxss")
    else {
        return Vec::new();
    };
    let mut entries = lxss
        .enum_keys()
        .flatten()
        .filter_map(|key| {
            let distro = lxss.open_subkey(&key).ok()?;
            let name: String = distro.get_value("DistributionName").ok()?;
            registration(&key, &name, distro.get_value("State").ok()?)
        })
        .collect::<Vec<_>>();
    entries.sort_by_key(|(_, name)| name.to_lowercase());
    entries
}

fn registration(key: &str, name: &str, state: u32) -> Option<(String, String)> {
    // Installed and running registrations, excluding incomplete installs.
    if !matches!(state, 1 | 2)
        || !key.starts_with('{')
        || !key.ends_with('}')
        || key.len() != 38
        || !key[1..37]
            .bytes()
            .all(|c| c.is_ascii_hexdigit() || c == b'-')
        || name.is_empty()
        || name.starts_with('-')
        || name.trim() != name
        || name.chars().any(char::is_control)
    {
        return None;
    }
    Some((format!("wsl/{key}"), name.to_owned()))
}

pub(crate) fn distributions() -> impl Iterator<Item = v1::TerminalSource> {
    registrations()
        .into_iter()
        .map(|(source, name)| v1::TerminalSource {
            source,
            label: format!("WSL · {name}"),
        })
}

pub(crate) fn resolve_wsl(request: &v1::TerminalCreateRequest) -> Result<String, crate::Error> {
    select_wsl(request, registrations())
}

fn select_wsl(
    request: &v1::TerminalCreateRequest,
    entries: Vec<(String, String)>,
) -> Result<String, crate::Error> {
    if request.profile.is_empty()
        && request.managed_session.is_empty()
        && let Some((_, name)) = entries.into_iter().find(|(id, _)| id == &request.source)
    {
        return Ok(name);
    }
    Err(crate::Error::Invalid(muster_agent::display!(
        daemon_errors::WINDOWS_WSL_SELECTION
    )))
}

#[derive(Debug)]
struct Adapter {
    exe: PathBuf,
    worker: Mutex<Option<Child>>,
}

pub fn adapter(exe: PathBuf) -> muster_terminal::TerminalKind {
    muster_terminal::TerminalKind::WindowsTerminal(Arc::new(Adapter {
        exe,
        worker: Mutex::new(None),
    }))
}

fn alias() -> Option<PathBuf> {
    let path =
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Microsoft/WindowsApps/wt.exe");
    (path.is_absolute() && path.symlink_metadata().is_ok()).then_some(path)
}

fn unavailable(error: impl std::fmt::Display) -> Error {
    Error::Unavailable(error.to_string())
}

impl Adapter {
    async fn call<M: Message + Default>(&self, req: Req) -> Result<M, Error> {
        let request = v1::Request { req: Some(req) }.encode_to_vec();
        if request.len() > MAX_PACKET {
            return Err(Error::Protocol("Terminal request too large".into()));
        }
        let mut slot = self.worker.lock().await;
        let mut child = match slot.take() {
            Some(child) => child,
            None => Command::new(&self.exe)
                .arg("--windows-terminal-worker")
                .creation_flags(DETACHED_PROCESS)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .map_err(unavailable)?,
        };
        let result = tokio::time::timeout(Duration::from_secs(2), async {
            let input = child.stdin.as_mut().unwrap();
            input.write_u32(request.len() as u32).await?;
            input.write_all(&request).await?;
            let out = child.stdout.as_mut().unwrap();
            let len = out.read_i32().await?;
            if len.unsigned_abs() as usize > MAX_PACKET {
                return Err(io::Error::other("Terminal response too large"));
            }
            let mut bytes = vec![0; len.unsigned_abs() as usize];
            out.read_exact(&mut bytes).await?;
            if len < 0 {
                return Err(io::Error::other(
                    String::from_utf8_lossy(&bytes).into_owned(),
                ));
            }
            M::decode(bytes.as_slice()).map_err(io::Error::other)
        })
        .await
        .map_err(|_| unavailable("Windows Terminal worker timed out"))?
        .map_err(unavailable)?;
        *slot = Some(child);
        Ok(result)
    }

    async fn launch(&self) -> anyhow::Result<TerminalSession> {
        let wt =
            alias().ok_or_else(|| anyhow::anyhow!("Windows Terminal launch alias unavailable"))?;
        // wt treats even a quoted semicolon as the start of another command.
        anyhow::ensure!(
            !self.exe.to_string_lossy().contains(';'),
            "Unsupported terminal helper path"
        );
        let nonce = hex::encode(rand::random::<[u8; 16]>());
        let listener = muster_local::Listener::bind(pipe_key(&nonce))?;
        let mut launcher = Command::new(wt)
            .args(["--window", "new", "new-tab", "--title", "Muster", "--"])
            .arg(&self.exe)
            .args(["--windows-terminal-shell", &nonce])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        tokio::spawn(async move {
            let _ = launcher.wait().await;
        });
        let (mut pipe, ()) = listener.accept().await?;
        let mut pid = 0;
        if unsafe { GetNamedPipeClientProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
            return Err(io::Error::last_os_error().into());
        }
        anyhow::ensure!(pipe.read_u8().await? == 1, "PowerShell did not start");
        // The open client connection pins the launch until the worker has
        // checked the package, session, account and live console.
        let tab_id = pid.to_string();
        let session = self
            .sessions()
            .await?
            .into_iter()
            .find(|s| s.tab_id == tab_id)
            .ok_or_else(|| anyhow::anyhow!("Windows Terminal did not expose the new console"))?;
        pipe.write_u8(1).await?;
        Ok(session)
    }
}

// Only used as an absolute name for muster-local's account-scoped pipe hash.
fn pipe_key(nonce: &str) -> PathBuf {
    PathBuf::from(format!(r"C:\MusterTerminal-{nonce}"))
}

/// Runs inside the explicitly requested Windows Terminal tab. No user command
/// line is accepted. No daemon state, device keys, or network are opened here.
pub async fn shell(nonce: &str) -> anyhow::Result<()> {
    muster_platform::require_ordinary_user()?;
    anyhow::ensure!(
        nonce.len() == 32 && nonce.bytes().all(|b| b.is_ascii_hexdigit()),
        "Invalid launch identifier"
    );
    let mut pipe = muster_local::connect(&pipe_key(nonce)).await?;
    let path = muster_terminal::pty::PtyConfig::default().shell;
    let mut child = Command::new(path).arg("-NoLogo").spawn()?;
    pipe.write_u8(1).await?;
    let _ = tokio::time::timeout(Duration::from_secs(10), pipe.read_u8()).await;
    drop(pipe);
    // Keep this console root alive through Ctrl+C in the child shell.
    loop {
        tokio::select! {
            result = child.wait() => { result?; return Ok(()); }
            _ = tokio::signal::ctrl_c() => {}
        }
    }
}

type Call<'a, T> =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<T, Error>> + Send + 'a>>;

impl Host for Adapter {
    fn can_launch(&self) -> bool {
        alias().is_some()
    }
    fn sessions(&self) -> Call<'_, Vec<TerminalSession>> {
        Box::pin(async {
            let list: TerminalSessionList =
                self.call(Req::TerminalSessions(Default::default())).await?;
            Ok(list.sessions)
        })
    }
    fn create(&self) -> Call<'_, TerminalSession> {
        Box::pin(async {
            tokio::time::timeout(Duration::from_secs(10), self.launch())
                .await
                .map_err(|_| unavailable("Windows Terminal launch timed out"))?
                .map_err(unavailable)
        })
    }
    fn screen<'a>(&'a self, id: &'a str) -> Call<'a, TerminalFrame> {
        Box::pin(self.call(Req::TerminalAttach(v1::TerminalAttachRequest {
            session: id.into(),
            since_rev: 0,
        })))
    }
    fn input<'a>(&'a self, id: &'a str, bytes: &'a [u8]) -> Call<'a, ()> {
        Box::pin(async move {
            if bytes.len() > muster_terminal::MAX_PASTE {
                return Err(Error::Protocol(
                    "Windows Terminal input exceeds the paste limit".into(),
                ));
            }
            let _: v1::Ack = self
                .call(Req::TerminalInput(v1::TerminalInputRequest {
                    session: id.into(),
                    bytes: bytes.to_vec(),
                    ..Default::default()
                }))
                .await?;
            Ok(())
        })
    }
}

/// The worker has no listener. Its only channel is the pair of inherited pipes.
pub fn worker() -> anyhow::Result<()> {
    muster_platform::require_ordinary_user()?;
    let mut input = File::from(io::stdin().as_handle().try_clone_to_owned()?);
    let mut output = File::from(io::stdout().as_handle().try_clone_to_owned()?);
    let owner = muster_local::process_user_sid(unsafe {
        std::os::windows::io::BorrowedHandle::borrow_raw(
            windows_sys::Win32::System::Threading::GetCurrentProcess(),
        )
    })?;
    let mut size = [0; 4];
    while input.read_exact(&mut size).is_ok() {
        let n = u32::from_be_bytes(size) as usize;
        anyhow::ensure!(n <= MAX_PACKET, "Terminal request too large");
        let mut bytes = vec![0; n];
        input.read_exact(&mut bytes)?;
        let req = v1::Request::decode(bytes.as_slice())?.req;
        let (success, bytes) = match dispatch(req, &owner) {
            Ok(result) => (1, result),
            Err(error) => (-1, error.to_string().into_bytes()),
        };
        anyhow::ensure!(bytes.len() <= MAX_PACKET, "Terminal response too large");
        output.write_all(&(success * bytes.len() as i32).to_be_bytes())?;
        output.write_all(&bytes)?;
        output.flush()?;
    }
    Ok(())
}

fn dispatch(req: Option<Req>, owner: &str) -> anyhow::Result<Vec<u8>> {
    let roots = os::roots(|h| muster_local::process_user_sid(h).is_ok_and(|s| s == owner))?;
    let (id, bytes) = match req {
        Some(Req::TerminalSessions(_)) => {
            let mut list = TerminalSessionList::default();
            for root in roots {
                if let Ok(console) = root.attach() {
                    let (cols, rows) = console.size();
                    list.sessions.push(TerminalSession {
                        id: console.id.clone(),
                        title: console.title(),
                        cols,
                        rows,
                        tab_id: root.pid.to_string(),
                        source: "windows-terminal".into(),
                        ..Default::default()
                    });
                }
            }
            list.sessions.sort_by(|a, b| a.id.cmp(&b.id));
            return Ok(list.encode_to_vec());
        }
        Some(Req::TerminalAttach(r)) => (r.session, None),
        Some(Req::TerminalInput(r)) => (r.session, Some(r.bytes)),
        _ => anyhow::bail!("Unsupported console request"),
    };
    let pid = id.split_once('-').and_then(|(n, _)| n.parse::<u32>().ok());
    if let Some(root) = roots.iter().find(|r| Some(r.pid) == pid)
        && let Ok(console) = root.attach()
        && console.id == id
    {
        if let Some(bytes) = bytes {
            console.input(&bytes)?;
            return Ok(v1::Ack {}.encode_to_vec());
        }
        let screen = console.read()?;
        let (cols, rows) = console.size();
        let mut frame = TerminalFrame {
            session: id,
            full: true,
            cols,
            rows,
            cursor_x: screen.x,
            cursor_y: screen.y,
            cursor_hidden: screen.hidden,
            ..Default::default()
        };
        for (i, cells) in screen.rows.iter().enumerate() {
            let mut x = screen.x;
            frame.lines.push(row(i as u32, cells, &mut x));
            if i as u32 == screen.y {
                frame.cursor_x = x;
            }
        }
        return Ok(frame.encode_to_vec());
    }
    anyhow::ensure!(bytes.is_none(), "Windows Terminal tab closed or changed");
    Ok(TerminalFrame {
        session: id,
        ended: true,
        ..Default::default()
    }
    .encode_to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wsl_requires_the_exact_live_registration_and_no_command_override() {
        let key = "{00000000-0000-0000-0000-000000000001}";
        assert!(registration(key, "-unknown", 1).is_none());
        assert!(registration(key, "Test", 0).is_none());
        assert!(registration(key, "Running", 2).is_some());
        let distro = registration(key, "Test Linux", 1).unwrap();
        let mut r = v1::TerminalCreateRequest {
            source: distro.0.clone(),
            ..Default::default()
        };
        assert_eq!(select_wsl(&r, vec![distro.clone()]).unwrap(), "Test Linux");
        assert!(select_wsl(&r, vec![]).is_err());
        r.profile = "other".into();
        assert!(select_wsl(&r, vec![distro.clone()]).is_err());
        r.profile.clear();
        r.source = "wsl/other".into();
        assert!(select_wsl(&r, vec![distro]).is_err());
    }
}
