//! Agent and standalone tmux services use separate sockets. Shells outlive UI attachments.
#[cfg(unix)]
mod standalone;
use crate::{
    Error, TerminalSession,
    pty::{PtyConfig, PtyService},
};
#[cfg(unix)]
pub use standalone::Standalone;
#[cfg(target_os = "linux")]
pub(crate) use standalone::shell_environment;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;

#[cfg(windows)]
const MAX_SOCKET_BYTES: usize = 107;

#[cfg(windows)]
const CLIENT_ENV: &[(&str, &str)] = &[
    ("MSYS", "noglob"),
    ("CHERE_INVOKING", "1"),
    ("SHELL", "/usr/bin/sh"),
    ("TERM", "xterm-256color"),
    ("TMUX", ""),
];
#[cfg(not(windows))]
const CLIENT_ENV: &[(&str, &str)] = &[];

pub struct TmuxService {
    pty: Arc<PtyService>,
    pub(crate) socket: PathBuf,
    #[cfg(windows)]
    short_socket: tokio::sync::OnceCell<String>,
    pub(crate) runs: Mutex<()>,
    program: Option<PathBuf>,
    sessions: Mutex<HashMap<String, String>>,
    prefix: String,
    #[cfg(unix)]
    home: Option<PathBuf>,
}
impl TmuxService {
    #[cfg(windows)]
    fn program() -> Option<PathBuf> {
        let root = match std::env::var_os("MUSTER_MSYS2_ROOT") {
            Some(root) => PathBuf::from(root),
            None => std::env::current_exe().ok()?.parent()?.join("msys64"),
        };
        let bin = root.join("usr/bin");
        let program = bin.join("tmux.exe");
        (root.is_absolute()
            && program.is_file()
            && bin.join("sh.exe").is_file()
            && bin.join("msys-2.0.dll").is_file())
        .then_some(program)
    }
    #[cfg(unix)]
    fn program() -> Option<PathBuf> {
        let mut candidates = vec![
            PathBuf::from("/opt/homebrew/bin/tmux"),
            PathBuf::from("/usr/local/bin/tmux"),
            PathBuf::from("/usr/bin/tmux"),
        ];
        if let Some(path) = std::env::var_os("PATH") {
            candidates.extend(
                std::env::split_paths(&path)
                    .filter(|p| p.is_absolute())
                    .map(|p| p.join("tmux")),
            );
        }
        candidates.into_iter().find(|p| p.is_file())
    }
    pub fn new(socket: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            pty: PtyService::new(PtyConfig::default()),
            socket,
            #[cfg(windows)]
            short_socket: tokio::sync::OnceCell::new(),
            runs: Mutex::new(()),
            program: Self::program(),
            sessions: Mutex::new(HashMap::new()),
            #[cfg(unix)]
            home: None,
            prefix: format!(
                "tmux-{}-{}-",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            ),
        })
    }
    pub fn available(&self) -> bool {
        self.program.is_some()
    }
    #[cfg(windows)]
    async fn msys_socket(&self) -> Result<String, Error> {
        // tmux copies the argument to sockaddr_un.sun_path before opening it.
        // Convert with the same MSYS runtime that will resolve the mount.
        let bin = self
            .program
            .as_deref()
            .and_then(Path::parent)
            .ok_or_else(|| Error::Unavailable("MSYS2 tmux is unavailable".into()))?;
        let mut cmd = tokio::process::Command::new(bin.join("cygpath.exe"));
        cmd.args(["-au", "--"])
            .arg(&self.socket)
            .stdin(std::process::Stdio::null())
            .env("LC_ALL", "C.UTF-8")
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .kill_on_drop(true);
        let output = tokio::time::timeout(Duration::from_secs(5), cmd.output())
            .await
            .map_err(|_| Error::Unavailable("MSYS2 socket path conversion timed out".into()))?
            .map_err(|e| {
                Error::Unavailable(format!(
                    "Cannot convert the long tmux socket path with cygpath: {e}"
                ))
            })?;
        let path = std::str::from_utf8(&output.stdout)
            .unwrap_or("")
            .trim_end_matches(['\r', '\n']);
        if !output.status.success() || !path.starts_with('/') || path.len() > MAX_SOCKET_BYTES {
            return Err(Error::Unavailable("The tmux socket path exceeds 107 bytes. Use a shorter node directory or a shorter MSYS2 mount path for that directory.".into()));
        }
        Ok(path.into())
    }

    async fn args(&self) -> Result<Vec<String>, Error> {
        let socket = self.socket.to_string_lossy();
        #[cfg(windows)]
        let socket = if socket.len() > MAX_SOCKET_BYTES {
            self.short_socket
                .get_or_try_init(|| self.msys_socket())
                .await?
                .as_str()
        } else {
            &socket
        };
        Ok(vec![
            // Capabilities that tmux normally enables after identifying a VT100-like client.
            #[cfg(windows)]
            "-T".into(),
            #[cfg(windows)]
            "bpaste,focus,title".into(),
            "-u".into(),
            "-f".into(),
            "/dev/null".into(),
            "-S".into(),
            socket.to_string(),
        ])
    }
    pub(crate) async fn run(&self, args: &[&str]) -> Result<std::process::Output, Error> {
        self.run_in(args, None).await
    }
    async fn run_in(
        &self,
        args: &[&str],
        directory: Option<&Path>,
    ) -> Result<std::process::Output, Error> {
        let program = self.program.as_ref().ok_or_else(|| {
            #[cfg(windows)]
            let message = "Install tmux in the host's MSYS2 runtime and configure MUSTER_MSYS2_ROOT for musterd";
            #[cfg(unix)]
            let message = "Install tmux on the session's device first";
            Error::Unavailable(message.into())
        })?;
        let mut cmd = tokio::process::Command::new(program);
        #[cfg(target_os = "linux")]
        if self.home.is_some() {
            standalone::shell_environment(cmd.as_std_mut());
        }
        // Control queries have no interactive input. The attached client gets its own PTY.
        cmd.stdin(std::process::Stdio::null());
        #[cfg(windows)]
        cmd.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        if let Some(directory) = directory {
            cmd.current_dir(directory);
        }
        cmd.args(self.args().await?)
            .args(args)
            .env_remove("TMUX")
            .envs(CLIENT_ENV.iter().copied())
            .kill_on_drop(true);
        // Starting MSYS2 tmux on its previous socket can take over five seconds
        // after the last session exits, including collection of the command output.
        let timeout = if cfg!(windows) && directory.is_some() {
            Duration::from_secs(15)
        } else {
            Duration::from_secs(5)
        };
        tokio::time::timeout(timeout, cmd.output())
            .await
            .map_err(|_| {
                Error::Unavailable(format!(
                    "tmux {} timed out; check the session before retrying",
                    args.first().unwrap_or(&"command")
                ))
            })?
            .map_err(|e| Error::Unavailable(format!("tmux: {e}")))
    }
    pub(crate) fn name(agent: &str) -> Result<String, Error> {
        if agent.is_empty() || agent.len() > 256 {
            return Err(Error::Protocol("invalid agent session id".into()));
        }
        Ok(format!(
            "muster-{}",
            agent
                .as_bytes()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect::<String>()
        ))
    }
    /// Serialized start/restart/end, scoped to exactly one provider session.
    /// An existing shell can be resumed even after its original cwd is removed.
    pub async fn action(&self, agent: &str, cwd: &str, action: i32) -> Result<String, Error> {
        if !(0..=2).contains(&action) {
            return Err(Error::Protocol("invalid terminal action".into()));
        }
        let name = Self::name(agent)?;
        let target = format!("={name}");
        let mut sessions = self.sessions.lock().await;
        sessions.retain(|_, id| self.pty.contains(id));
        let exists = self
            .run(&["has-session", "-t", &target])
            .await?
            .status
            .success();
        // Validate before a destructive restart, but not before resume/end.
        if action != 1
            && (!exists || action == 2)
            && (!Path::new(cwd).is_absolute() || !Path::new(cwd).is_dir())
        {
            return Err(Error::Protocol(
                "Session working directory is missing or unavailable".into(),
            ));
        }
        let create = [
            "new-session",
            "-d",
            "-s",
            &name,
            "-c",
            ".",
            "-x",
            "120",
            "-y",
            "40",
        ];
        if exists && action != 0 {
            let instance = self.session_target(&name).await?;
            let old = self.handle(&instance).await?;
            let mut commands = vec!["kill-session", "-t", &instance];
            let directory = if action == 2 {
                // Keep the client on the server while replacing its last session.
                // A second client could otherwise connect to an exiting server.
                commands.push(";");
                commands.extend(create);
                Some(Path::new(cwd))
            } else {
                None
            };
            Self::checked_output(self.run_in(&commands, directory).await?)?;
            if let Some(id) = sessions.remove(&old) {
                let _ = self.pty.close(&id).await;
            }
        } else if !exists && action != 1 {
            // Enforce the directory limit before starting a detached process.
            // The sessions lock also serializes concurrent creation attempts.
            #[cfg(unix)]
            if self.home.is_some()
                && self.directory().await?.len() >= PtyConfig::default().max_sessions
            {
                return Err(Error::Unavailable("too many terminal sessions".into()));
            }
            Self::checked_output(self.run_in(&create, Some(Path::new(cwd))).await?)?;
        }
        if action == 1 {
            return Ok(String::new());
        }
        let target = self.session_target(&name).await?;
        let mut handle = self.handle(&target).await?;
        if handle.is_empty() {
            handle = format!(
                "tmux-v1-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_nanos()
            );
            self.checked(&["set-option", "-t", &target, "@muster_terminal_id", &handle])
                .await?;
        }
        Self::validate_handle(&handle)?;
        self.connect(&mut sessions, &handle, &target).await?;
        Ok(handle)
    }

    async fn checked(&self, args: &[&str]) -> Result<String, Error> {
        Self::checked_output(self.run(args).await?)
    }

    fn checked_output(result: std::process::Output) -> Result<String, Error> {
        if !result.status.success() {
            return Err(Error::Unavailable(
                String::from_utf8_lossy(&result.stderr).trim().into(),
            ));
        }
        Ok(String::from_utf8_lossy(&result.stdout).trim().into())
    }

    async fn session_target(&self, name: &str) -> Result<String, Error> {
        // display-message takes a pane target. The colon identifies the exact
        // session component even when its active window has a different name.
        let row = self
            .checked(&[
                "display-message",
                "-p",
                "-t",
                &format!("={name}:"),
                "#{session_name}\t#{session_id}",
            ])
            .await?;
        row.split_once('\t')
            .filter(|(actual, id)| *actual == name && Self::is_native_id(id))
            .map(|(_, id)| id.to_owned())
            .ok_or_else(|| Error::NotFound("Managed terminal identity unavailable".into()))
    }

    fn is_native_id(id: &str) -> bool {
        id.strip_prefix('$')
            .is_some_and(|suffix| !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()))
    }

    async fn handle(&self, target: &str) -> Result<String, Error> {
        self.checked(&[
            "display-message",
            "-p",
            "-t",
            target,
            "#{@muster_terminal_id}",
        ])
        .await
    }

    fn validate_handle(handle: &str) -> Result<(), Error> {
        if !handle.starts_with("tmux-v1-")
            || handle.len() > 96
            || !handle
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        {
            return Err(Error::NotFound(
                "managed terminal handle is invalid or obsolete; reconnect from its conversation"
                    .into(),
            ));
        }
        Ok(())
    }

    /// Resolve an opaque terminal handle to the original exact agent identity.
    /// The managed name is an encoding, never a title/directory heuristic.
    pub async fn agent_session(&self, handle: &str) -> Result<String, Error> {
        let target = self.target(handle).await?;
        let name = self
            .checked(&["display-message", "-p", "-t", &target, "#{session_name}"])
            .await?;
        let encoded = name
            .strip_prefix("muster-")
            .filter(|s| !s.is_empty() && s.len() <= 512 && s.len() % 2 == 0)
            .ok_or_else(|| Error::NotFound("Managed terminal identity unavailable".into()))?;
        let bytes = encoded
            .as_bytes()
            .chunks_exact(2)
            .map(|pair| {
                let text = std::str::from_utf8(pair)
                    .map_err(|_| Error::NotFound("Invalid terminal identity".into()))?;
                u8::from_str_radix(text, 16)
                    .map_err(|_| Error::NotFound("Invalid terminal identity".into()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        String::from_utf8(bytes).map_err(|_| Error::NotFound("Invalid terminal identity".into()))
    }

    /// Lookup never creates a shell and never falls back to a title or cwd.
    async fn target(&self, handle: &str) -> Result<String, Error> {
        Self::validate_handle(handle)?;
        let result = self
            .run(&[
                "list-sessions",
                "-F",
                "#{@muster_terminal_id}\t#{session_name}\t#{session_id}",
            ])
            .await?;
        if result.status.success() {
            for row in String::from_utf8_lossy(&result.stdout).lines() {
                let parts: Vec<_> = row.split('\t').collect();
                if let [id, name, target] = parts.as_slice()
                    && *id == handle
                    && name.strip_prefix("muster-").is_some_and(|suffix| {
                        !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_hexdigit())
                    })
                    && Self::is_native_id(target)
                {
                    return Ok((*target).into());
                }
            }
        }
        Err(Error::NotFound(
            "managed terminal ended; reconnect from its conversation".into(),
        ))
    }

    async fn connect(
        &self,
        sessions: &mut HashMap<String, String>,
        handle: &str,
        target: &str,
    ) -> Result<String, Error> {
        if let Some(id) = sessions.get(handle)
            && self.pty.contains(id)
        {
            return Ok(id.clone());
        }
        #[cfg(windows)]
        {
            // On ConPTY, fragments of tmux's DA probes can become shell input.
            // An equivalent clear starting with CR and no XT tells tmux to
            // use terminfo directly. Keep the other private-server overrides.
            const CONPTY: &str = r"xterm-256color:XT@:clear=\015\033[H\033[2J";
            let existing = self
                .checked(&["show-options", "-sv", "terminal-overrides"])
                .await?;
            if !existing.lines().any(|line| line == CONPTY) {
                self.checked(&["set-option", "-sa", "terminal-overrides", CONPTY])
                    .await?;
            }
        }
        // The native client is permanently bound to this session instance. Do
        // not let tmux switch it to another session when this one is destroyed.
        let mut args = self.args().await?;
        args.extend([
            "if-shell".into(),
            "-F".into(),
            "-t".into(),
            target.into(),
            format!("#{{==:#{{@muster_terminal_id}},{handle}}}"),
            format!("attach-session -t {}", shell_quote(target)),
            "display-message 'Muster session ended; reconnect from its conversation'".into(),
        ]);
        // detach-on-destroy is a session option: detach instead of switching.
        self.checked(&["set-option", "-t", target, "detach-on-destroy", "on"])
            .await?;
        let TerminalSession { id, .. } = self
            .pty
            .create_command(
                self.program.as_ref().unwrap(),
                &args,
                None,
                &self.prefix,
                CLIENT_ENV,
            )
            .await?;
        sessions.insert(handle.into(), id.clone());
        Ok(id)
    }

    async fn resolve(&self, handle: &str) -> Result<String, Error> {
        Self::validate_handle(handle)?;
        let mut sessions = self.sessions.lock().await;
        if let Some(id) = sessions.get(handle)
            && self.pty.contains(id)
        {
            return Ok(id.clone());
        }
        sessions.remove(handle);
        let target = self.target(handle).await?;
        self.connect(&mut sessions, handle, &target).await
    }

    /// A native app starts this as a fresh process. Handle validation happens
    /// both here and atomically in tmux immediately before attaching.
    #[cfg(unix)]
    pub async fn native_command(&self, handle: &str) -> Result<String, Error> {
        let (command, _) = self.desktop_commands(handle).await?;
        Ok(format!("/bin/sh -c {}", shell_quote(&command)))
    }

    /// Commands are bound to the server-side generation. The
    /// conditional and attach execute on the same tmux command queue.
    async fn desktop_commands(&self, handle: &str) -> Result<(String, String), Error> {
        let program = self
            .program
            .as_ref()
            .ok_or_else(|| Error::Unavailable("tmux is unavailable".into()))?;
        let target = self.target(handle).await?;
        let args = self.args().await?;
        let condition = format!("#{{==:#{{@muster_terminal_id}},{handle}}}");
        let attach = format!("attach-session -f ignore-size -t {}", shell_quote(&target));
        let guard = [
            "if-shell",
            "-F",
            "-t",
            &target,
            &condition,
            &attach,
            "display-message 'Muster session ended; reconnect from its conversation'",
        ];
        let args = args
            .iter()
            .map(|s| shell_quote(s))
            .collect::<Vec<_>>()
            .join(" ");
        let tail = guard.map(shell_quote).join(" ");
        #[cfg(unix)]
        {
            let program = shell_quote(&program.to_string_lossy());
            Ok((
                format!("env -u TMUX {program} {args} {tail}"),
                format!("env -u TMUX {program} {args} -CC {tail}"),
            ))
        }
        #[cfg(windows)]
        {
            // The initial MSYS executable can expand braces in native arguments.
            // Give sh a single script; its quoted tmux format reaches tmux intact.
            let sh = powershell_quote(&program.with_file_name("sh.exe").to_string_lossy());
            let script =
                format!("unset TMUX; export TERM=xterm-256color; exec /usr/bin/tmux {args} {tail}");
            Ok((
                format!("& {sh} -c {}", powershell_quote(&script)),
                String::new(),
            ))
        }
    }

    async fn public_sessions(&self, mut list: Vec<TerminalSession>) -> Vec<TerminalSession> {
        let bindings = self.sessions.lock().await;
        list.retain_mut(|session| {
            if let Some((handle, _)) = bindings.iter().find(|(_, id)| **id == session.id) {
                session.id = handle.clone();
                true
            } else {
                false
            }
        });
        list
    }

    pub async fn sessions(&self) -> Result<Vec<TerminalSession>, Error> {
        #[cfg(unix)]
        if self.home.is_some() {
            return self.directory().await;
        }
        Ok(self.public_sessions(self.pty.sessions().await?).await)
    }

    pub async fn watch_sessions(
        &self,
        out: tokio::sync::mpsc::Sender<Vec<TerminalSession>>,
    ) -> Result<(), Error> {
        #[cfg(unix)]
        if self.home.is_some() {
            let mut previous = None;
            loop {
                let list = self.directory().await?;
                if previous.as_ref() != Some(&list) {
                    if out.send(list.clone()).await.is_err() {
                        return Ok(());
                    }
                    previous = Some(list);
                }
                tokio::select! {
                    _ = out.closed() => return Ok(()),
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                }
            }
        }
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let watcher = self.pty.watch_sessions(tx);
        tokio::pin!(watcher);
        loop {
            tokio::select! {
                _ = out.closed() => return Ok(()),
                result = &mut watcher => return result,
                Some(list) = rx.recv() => {
                    if out.send(self.public_sessions(list).await).await.is_err() { return Ok(()); }
                }
            }
        }
    }

    pub async fn attach(
        &self,
        handle: &str,
        since_rev: u64,
        out: tokio::sync::mpsc::Sender<muster_proto::v1::TerminalFrame>,
    ) -> Result<(), Error> {
        let id = self.resolve(handle).await?;
        #[cfg(unix)]
        if self.home.is_some() {
            return self.pty.attach(&id, since_rev, out).await;
        }
        let (desktop, iterm2) = self.desktop_commands(handle).await?;
        let (tx, mut rx) = tokio::sync::mpsc::channel(16);
        let reader = self.pty.attach(&id, since_rev, tx);
        tokio::pin!(reader);
        let decorate = |mut frame: muster_proto::v1::TerminalFrame| {
            frame.session = handle.into();
            if frame.full {
                frame.desktop_attach_command = desktop.clone();
                frame.iterm2_attach_command = iterm2.clone();
            }
            frame
        };
        loop {
            tokio::select! {
                _ = out.closed() => return Ok(()),
                result = &mut reader => {
                    while let Ok(frame) = rx.try_recv() {
                        if out.send(decorate(frame)).await.is_err() { break; }
                    }
                    return result;
                }
                Some(frame) = rx.recv() => {
                    if out.send(decorate(frame)).await.is_err() { return Ok(()); }
                }
            }
        }
    }

    pub async fn input(&self, handle: &str, bytes: &[u8]) -> Result<(), Error> {
        self.pty.input(&self.resolve(handle).await?, bytes).await
    }
    pub async fn resize(&self, handle: &str, cols: u32, rows: u32) -> Result<(), Error> {
        self.pty
            .resize(&self.resolve(handle).await?, cols, rows)
            .await
    }
    pub async fn history(
        &self,
        handle: &str,
        lines: u32,
    ) -> Result<Vec<muster_proto::v1::TerminalLine>, Error> {
        self.pty.history(&self.resolve(handle).await?, lines).await
    }
    #[cfg(windows)]
    pub async fn detach_clients(&self) {
        // These handles belong to our ConPTY clients. The tmux server owns the shells.
        let mut sessions = self.sessions.lock().await;
        for (_, client) in sessions.drain() {
            if self.pty.contains(&client) {
                let _ = self.pty.close(&client).await;
            }
        }
    }

    /// TerminalClose ends a standalone shell. Agent shells require AgentTerminal END.
    pub async fn close(&self, handle: &str) -> Result<(), Error> {
        #[cfg(unix)]
        if self.home.is_some() {
            let target = self.target(handle).await?;
            self.checked(&[
                "if-shell",
                "-F",
                "-t",
                &target,
                &format!("#{{==:#{{@muster_terminal_id}},{handle}}}"),
                &format!("kill-session -t {}", shell_quote(&target)),
            ])
            .await?;
            return Ok(());
        }
        self.target(handle).await.map(|_| ())
    }
}

#[cfg(windows)]
fn powershell_quote(value: &str) -> String {
    // PowerShell also accepts typographic single quotes as delimiters.
    let mut literal = String::from("'");
    for ch in value.chars() {
        if matches!(ch, '\'' | '‘' | '’' | '‚' | '‛') {
            literal.push(ch);
        }
        literal.push(ch);
    }
    literal.push('\'');
    literal
}

fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(all(windows, test))]
#[path = "tmux_windows_tests.rs"]
mod windows_tests;

#[cfg(all(unix, test))]
mod tests {
    use super::*;
    #[test]
    fn names_are_exact_bounded_and_do_not_alias_shell_metacharacters() {
        assert_ne!(
            TmuxService::name("one:two").unwrap(),
            TmuxService::name("one/two").unwrap()
        );
        assert!(
            TmuxService::name("a; $(touch bad)")
                .unwrap()
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        );
        assert!(TmuxService::name("").is_err());
        assert!(TmuxService::name(&"a".repeat(257)).is_err());
    }
    #[test]
    fn native_session_ids_require_a_numeric_suffix() {
        assert!(TmuxService::is_native_id("$0"));
        assert!(TmuxService::is_native_id("$123"));
        for invalid in ["", "$", "1", "%1", "$1:"] {
            assert!(!TmuxService::is_native_id(invalid));
        }
    }

    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let t = TmuxService::new(self.0.join("s"));
            if let Some(p) = &t.program {
                let _ = std::process::Command::new(p)
                    .arg("-S")
                    .arg(&t.socket)
                    .arg("kill-server")
                    .output();
            }
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    async fn wait_text(service: &TmuxService, id: &str, expected: &str) {
        for _ in 0..100 {
            let text = service
                .history(id, 100)
                .await
                .unwrap()
                .into_iter()
                .map(|l| l.text)
                .collect::<Vec<_>>()
                .join("\n");
            if text.contains(expected) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        panic!(
            "terminal did not produce expected text: {expected}; {:?}",
            service
                .history(id, 100)
                .await
                .unwrap()
                .iter()
                .map(|l| &l.text)
                .collect::<Vec<_>>()
        );
    }
    #[tokio::test]
    #[ignore = "requires installed tmux; isolated socket and PTYs, no GUI automation"]
    async fn real_desktop_attach_commands_share_shell_and_reject_stale_generation() {
        let root = PathBuf::from(format!(
            "/tmp/muster-desktop-{} 'x",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup = Cleanup(root.clone());
        let service = TmuxService::new(root.join("s"));
        let handle = service
            .action("desktop-test", root.to_str().unwrap(), 0)
            .await
            .unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        let svc = service.clone();
        let id = handle.clone();
        let stream = tokio::spawn(async move { svc.attach(&id, 0, tx).await });
        let first = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(first.full);
        assert_eq!(first.session, handle);
        assert!(!first.desktop_attach_command.is_empty());
        assert!(!first.iterm2_attach_command.is_empty());
        let desktop = PtyService::new(PtyConfig::default());
        let mut clients = Vec::new();
        let native_command = service.native_command(&handle).await.unwrap();
        let mut control = None;
        for (command, control_mode) in [
            (&first.desktop_attach_command, false),
            (&first.iterm2_attach_command, true),
            (&native_command, false),
        ] {
            // Execute exactly the command the UI offers, including shell quoting.
            let client = desktop
                .create_command(
                    Path::new("/bin/sh"),
                    &["-c".into(), command.clone()],
                    None,
                    "desktop-",
                    &[],
                )
                .await
                .unwrap();
            if control_mode {
                control = Some((client.id.clone(), desktop.test_output(&client.id)));
            } else {
                clients.push(client.id);
            }
        }
        let target = format!("={}", TmuxService::name("desktop-test").unwrap());
        let mut attached = false;
        for _ in 0..100 {
            let flags = service
                .checked(&["list-clients", "-t", &target, "-F", "#{client_flags}"])
                .await
                .unwrap();
            if flags
                .lines()
                .filter(|line| line.contains("ignore-size"))
                .count()
                == 3
            {
                attached = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert!(
            attached,
            "normal, control-mode and native initial commands must attach"
        );
        service
            .input(&handle, b"printf '%s%s\\n' DESKTOP -SHARED\r")
            .await
            .unwrap();
        wait_text(&service, &handle, "DESKTOP-SHARED").await;
        // tmux -CC wraps its control stream in DCS. A VT grid must
        // consume those bytes without displaying them. Check the output
        // notifications on that exact PTY, allowing split reads.
        let (id, mut stream_bytes) = control.unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            let mut partial = Vec::new();
            let mut output = String::new();
            loop {
                let chunk = stream_bytes.recv().await.unwrap();
                for byte in chunk {
                    if byte != b'\n' {
                        partial.push(byte);
                        continue;
                    }
                    if let Some(line) = String::from_utf8_lossy(&partial).strip_prefix("%output ")
                        && let Some((_, text)) = line.split_once(' ')
                    {
                        output.push_str(text.trim_end_matches('\r'));
                        if output.contains("DESKTOP-SHARED") {
                            return;
                        }
                    }
                    partial.clear();
                }
            }
        })
        .await
        .expect("iTerm2 control client must receive the shared output");
        desktop.close(&id).await.unwrap();
        for id in &clients {
            let mut seen = false;
            for _ in 0..100 {
                let output = desktop.history(id, 100).await.unwrap();
                if output
                    .iter()
                    .any(|line| line.text.contains("DESKTOP-SHARED"))
                {
                    seen = true;
                    break;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            assert!(seen, "desktop client must see shared output");
            desktop.close(id).await.unwrap();
        }
        drop(rx);
        tokio::time::timeout(Duration::from_secs(2), stream)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        service.close(&handle).await.unwrap();
        service
            .input(&handle, b"printf '%s%s\\n' STILL -RUNNING\r")
            .await
            .unwrap();
        wait_text(&service, &handle, "STILL-RUNNING").await;
        let new_handle = service
            .action("desktop-test", root.to_str().unwrap(), 2)
            .await
            .unwrap();
        assert_ne!(handle, new_handle);
        // A copied command from the old generation must exit without attaching.
        let stale = desktop
            .create_command(
                Path::new("/bin/sh"),
                &["-c".into(), first.desktop_attach_command],
                None,
                "stale-",
                &[],
            )
            .await
            .unwrap();
        for _ in 0..100 {
            if !desktop.contains(&stale.id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert!(
            !desktop.contains(&stale.id),
            "stale command must not attach to replacement"
        );
        service.action("desktop-test", "", 1).await.unwrap();
    }

    #[tokio::test]
    #[ignore = "requires installed tmux; uses an isolated socket and temporary workspace"]
    async fn real_code_runs_preserve_cwd_exit_output_and_never_repeat() {
        use muster_proto::v1::TerminalRunRequest;
        let root = PathBuf::from(format!(
            "/tmp/muster-run-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup = Cleanup(root.clone());
        let cwd = root.join("work ' $(literal)");
        std::fs::create_dir(&cwd).unwrap();
        let service = TmuxService::new(root.join("s"));
        assert!(service.available());
        let dir = cwd.to_str().unwrap();
        let terminal = service.action("original", dir, 0).await.unwrap();
        service.input(&terminal, b"sleep 30\r").await.unwrap();
        let request = TerminalRunRequest {
            session: "original".into(),
            op_id: "once".into(),
            auto_return: true,
            cwd: dir.into(),
            language: "sh".into(),
            code: "printf 'once\\n' >> count; pwd; printf 'RESULT-OK\\n'; exit 7".into(),
            ..Default::default()
        };
        assert!(
            service
                .start_run("/tmp", &request, &[], "phone")
                .await
                .is_err()
        );
        let id = service
            .start_run(dir, &request, &[], "phone")
            .await
            .unwrap();
        let resumed = TmuxService::new(root.join("s"));
        let mut completed = None;
        for _ in 0..100 {
            let records = resumed.run_list("original").await.unwrap();
            if let Some(r) = records
                .into_iter()
                .find(|r| r.id == id && r.state == "completed")
            {
                completed = Some(r);
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        let result = completed.expect("run should finish without disturbing busy original shell");
        assert_eq!(result.return_owner, "phone");
        assert!(result.exit_known);
        assert_eq!(result.exit_code, 7);
        assert!(result.output.contains(dir), "{}", result.output);
        assert!(result.output.contains("RESULT-OK"));
        assert_eq!(
            result.output.lines().count(),
            2,
            "Capture must contain command output only: {}",
            result.output
        );
        assert!(!result.truncated);
        assert!(
            resumed
                .start_run(dir, &request, &[], "phone")
                .await
                .is_err()
        );
        assert_eq!(
            std::fs::read_to_string(cwd.join("count")).unwrap(),
            "once\n"
        );
        assert!(resumed.run_list("other").await.unwrap().is_empty());
        resumed.action("original", "", 1).await.unwrap();
        assert_eq!(
            resumed.run_list("original").await.unwrap()[0].output,
            result.output
        );
        let large=TerminalRunRequest {op_id:"large".into(),code:"i=0; while [ $i -lt 4000 ]; do printf 'line-%s-abcdefghijklmnopqrstuvwxyz\\n' \"$i\"; i=$((i+1)); done".into(),..request.clone()};
        let large_id = resumed.start_run(dir, &large, &[], "phone").await.unwrap();
        for _ in 0..100 {
            let runs = resumed.run_list("original").await.unwrap();
            let r = runs.iter().find(|r| r.id == large_id).unwrap();
            if r.state == "completed" {
                assert!(r.truncated);
                assert!(r.output.len() <= 32768);
                assert!(r.output.contains("line-3999"));
                return;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        panic!("large output run did not finish");
    }
    #[tokio::test]
    #[ignore = "requires an installed tmux; uses an isolated test socket"]
    async fn real_tmux_cwd_reconnect_restart_and_end() {
        let root = PathBuf::from(format!(
            "/tmp/muster-tmux-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let _cleanup = Cleanup(root.clone());
        let cwd = root.join("work ' $(literal) #{session_id}");
        std::fs::create_dir(&cwd).unwrap();
        let service = TmuxService::new(root.join("s"));
        assert!(service.available(), "install tmux before running this test");
        let dir = cwd.to_str().unwrap();
        let first = service.action("agent-one", dir, 0).await.unwrap();
        assert_eq!(service.action("agent-one", dir, 0).await.unwrap(), first);
        service.input(&first, b"pwd\r").await.unwrap();
        wait_text(&service, &first, "work ' $(literal) #{session_id}").await;
        service
            .input(
                &first,
                b"export MUSTER_TMUX_PROBE=preserved; printf '%s%s\\n' READY -ONE\r",
            )
            .await
            .unwrap();
        wait_text(&service, &first, "READY-ONE").await;
        // Recreating the Rust service attaches to the existing tmux shell.
        let resumed = TmuxService::new(root.join("s"));
        // A saved handle reconnects without an AgentTerminal start mutation.
        resumed
            .input(&first, b"printf 'RECOVERED=%s\\n' \"$MUSTER_TMUX_PROBE\"\r")
            .await
            .unwrap();
        wait_text(&resumed, &first, "RECOVERED=preserved").await;
        let second = resumed
            .action("agent-one", "/missing/old-cwd", 0)
            .await
            .unwrap();
        assert_eq!(first, second);
        resumed.close(&second).await.unwrap();
        resumed
            .input(&second, b"printf '%s%s\\n' DETACH -ALIVE\r")
            .await
            .unwrap();
        wait_text(&resumed, &second, "DETACH-ALIVE").await;
        wait_text(&resumed, &second, "READY-ONE").await;
        resumed
            .input(&second, b"printf 'VALUE=%s\\n' \"$MUSTER_TMUX_PROBE\"\r")
            .await
            .unwrap();
        wait_text(&resumed, &second, "VALUE=preserved").await;
        // Invalid restart must preserve the existing shell.
        assert!(
            resumed
                .action("agent-one", "/missing/muster-test-dir", 2)
                .await
                .is_err()
        );
        assert_eq!(resumed.action("agent-one", dir, 0).await.unwrap(), second);
        let restarted = resumed.action("agent-one", dir, 2).await.unwrap();
        assert_ne!(restarted, second);
        // A fresh daemon cannot turn an obsolete handle into the new shell.
        let fresh = TmuxService::new(root.join("s"));
        assert!(fresh.input(&second, b"echo MUST-NOT-RUN\r").await.is_err());
        // The prompt need not include the working directory.
        resumed.input(&restarted, b"pwd\r").await.unwrap();
        wait_text(&resumed, &restarted, "work ' $(literal) #{session_id}").await;
        resumed
            .input(
                &restarted,
                b"printf 'AFTER=%s\\n' \"${MUSTER_TMUX_PROBE:-fresh}\"\r",
            )
            .await
            .unwrap();
        wait_text(&resumed, &restarted, "AFTER=fresh").await;
        let other = resumed.action("agent-two", dir, 0).await.unwrap();
        assert!(resumed.session_target("muster-missing").await.is_err());
        assert_ne!(restarted, other);
        assert_eq!(resumed.agent_session(&other).await.unwrap(), "agent-two");
        assert_eq!(resumed.action("agent-one", "", 0).await.unwrap(), restarted);
        assert_eq!(
            resumed.agent_session(&restarted).await.unwrap(),
            "agent-one"
        );
        resumed.input(&other, b"pwd\r").await.unwrap();
        wait_text(&resumed, &other, "work ' $(literal) #{session_id}").await;
        resumed.action("agent-one", "", 1).await.unwrap();
        let target = format!("={}", TmuxService::name("agent-one").unwrap());
        assert!(
            !resumed
                .run(&["has-session", "-t", &target])
                .await
                .unwrap()
                .status
                .success()
        );
        resumed
            .input(&other, b"printf 'OTHER-ALIVE\\n'\r")
            .await
            .unwrap();
        wait_text(&resumed, &other, "OTHER-ALIVE").await;
        resumed.action("agent-two", "", 1).await.unwrap();
    }
}
