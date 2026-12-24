//! Independent, host-owned terminal-directory shells (ADR 0015).
use super::*;

#[derive(Clone, Debug)]
pub struct Standalone {
    socket: PathBuf,
    home: PathBuf,
    program: PathBuf,
}

/// The service account is already the shell user. Do not pass daemon
/// configuration or systemd socket activation variables into a shell.
#[cfg(target_os = "linux")]
pub(crate) fn shell_environment(cmd: &mut std::process::Command) {
    if std::env::var_os("MUSTER_SERVICE_UID").is_some() {
        cmd.env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .env("LANG", "C.UTF-8");
        for name in ["HOME", "USER", "LOGNAME", "SHELL"] {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
    }
}

impl Standalone {
    pub fn local(dir: &Path) -> Option<Self> {
        // SAFETY: geteuid takes no arguments.
        if unsafe { libc::geteuid() } == 0 {
            return None;
        }
        let home = PathBuf::from(std::env::var_os("HOME")?);
        if !home.is_absolute() || !home.is_dir() {
            return None;
        }
        Some(Self {
            program: TmuxService::program()?,
            socket: dir.join("shell.sock"),
            home,
        })
    }
}

impl TmuxService {
    pub(crate) fn standalone(config: Standalone) -> Arc<Self> {
        let mut service = Self::new(config.socket);
        let s = Arc::get_mut(&mut service).unwrap();
        s.home = Some(config.home);
        s.program = Some(config.program);
        service
    }

    pub(crate) async fn new_shell(&self) -> Result<TerminalSession, Error> {
        let home = self
            .home
            .as_deref()
            .and_then(Path::to_str)
            .ok_or_else(|| Error::Protocol("Managed shells require an Agent session".into()))?;
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let handle = self
            .action(&format!("shell-{}-{nonce}", std::process::id()), home, 0)
            .await?;
        Ok(TerminalSession {
            id: handle,
            source: "tmux".into(),
            ..Default::default()
        })
    }

    pub(super) async fn directory(&self) -> Result<Vec<TerminalSession>, Error> {
        let format = concat!(
            "#{@muster_terminal_id}\t#{session_id}\t",
            "#{window_width}\t#{window_height}\t#{window_name}"
        );
        let result = self.run(&["list-sessions", "-F", format]).await?;
        if !result.status.success() {
            let message = String::from_utf8_lossy(&result.stderr);
            if message.contains("No such file")
                || message.contains("no server running")
                || message.contains("no sessions")
            {
                return Ok(Vec::new());
            }
            return Err(Error::Unavailable(message.trim().into()));
        }
        let mut list = Vec::new();
        for row in String::from_utf8_lossy(&result.stdout).lines() {
            let fields: Vec<_> = row.splitn(5, '\t').collect();
            let [handle, session, cols, rows, window] = fields.as_slice() else {
                continue;
            };
            if Self::validate_handle(handle).is_err() || !Self::is_native_id(session) {
                continue;
            }
            list.push(TerminalSession {
                id: handle.to_string(),
                source: "tmux".into(),
                title: format!("tmux {} · {}", &session[1..], window),
                cols: cols.parse().unwrap_or_default(),
                rows: rows.parse().unwrap_or_default(),
                ..Default::default()
            });
        }
        Ok(list)
    }
}
