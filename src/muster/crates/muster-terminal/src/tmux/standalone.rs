//! Independent, host-owned terminal-directory shells (ADR 0473).
use super::*;

#[derive(Clone, Debug)]
pub struct Standalone {
    socket: PathBuf,
    home: PathBuf,
    program: PathBuf,
    #[cfg(target_os = "linux")]
    user: Option<User>,
}

#[cfg(target_os = "linux")]
#[derive(Clone, Debug)]
pub(crate) struct User {
    pub(crate) uid: u32,
    pub(crate) gid: u32,
    name: String,
    home: PathBuf,
    shell: PathBuf,
}

#[cfg(target_os = "linux")]
impl User {
    fn lookup(name: &str) -> Result<Self, Error> {
        let invalid = || Error::Unavailable("tmux requires an unprivileged local account".into());
        if name.is_empty()
            || name.starts_with('-')
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return Err(invalid());
        }
        let entry = std::process::Command::new("/usr/bin/getent")
            .args(["passwd", name])
            .output()
            .map_err(|_| invalid())?;
        if !entry.status.success() {
            return Err(invalid());
        }
        let entry = std::str::from_utf8(&entry.stdout)
            .map_err(|_| invalid())?
            .trim_end();
        let fields: Vec<_> = entry.split(':').collect();
        let [account, _, uid, gid, _, home, shell] = fields.as_slice() else {
            return Err(invalid());
        };
        let uid: u32 = uid.parse().map_err(|_| invalid())?;
        let gid: u32 = gid.parse().map_err(|_| invalid())?;
        if *account != name
            || uid == 0
            || gid == 0
            || uid == u32::MAX
            || gid == u32::MAX
            || !Path::new(home).is_absolute()
            || !Path::new(shell).is_absolute()
        {
            return Err(invalid());
        }
        Ok(Self {
            uid,
            gid,
            name: name.into(),
            home: home.into(),
            shell: shell.into(),
        })
    }

    pub(crate) fn configure(&self, cmd: &mut std::process::Command) {
        use std::os::unix::process::CommandExt;
        // CommandExt::uid clears inherited supplementary groups before exec.
        cmd.gid(self.gid)
            .uid(self.uid)
            .current_dir(&self.home)
            .env_clear()
            .env("HOME", &self.home)
            .env("USER", &self.name)
            .env("LOGNAME", &self.name)
            .env("SHELL", &self.shell)
            .env("LANG", "C.UTF-8")
            .env("PATH", "/usr/local/bin:/usr/bin:/bin");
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
            #[cfg(target_os = "linux")]
            user: None,
        })
    }

    #[cfg(target_os = "linux")]
    pub fn for_user(name: &str) -> Result<Self, Error> {
        let user = User::lookup(name)?;
        let program = PathBuf::from("/usr/bin/tmux");
        // SAFETY: geteuid takes no arguments.
        if unsafe { libc::geteuid() } != 0 || !program.is_file() {
            return Err(Error::Unavailable(
                "system tmux needs a root daemon and /usr/bin/tmux".into(),
            ));
        }
        Ok(Self {
            socket: PathBuf::from("muster-directory"),
            home: user.home.clone(),
            program,
            user: Some(user),
        })
    }
}

impl TmuxService {
    pub(crate) fn standalone(config: Standalone) -> Arc<Self> {
        let mut service = Self::new(config.socket);
        let s = Arc::get_mut(&mut service).unwrap();
        s.home = Some(config.home);
        s.program = Some(config.program);
        #[cfg(target_os = "linux")]
        {
            Arc::get_mut(&mut s.pty).unwrap().user = config.user;
        }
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
