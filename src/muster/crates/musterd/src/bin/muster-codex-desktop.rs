//! Opt-in desktop relay. Bridge only the desktop's own app-server (ADR 0005).
#[cfg(not(any(target_os = "macos", windows)))]
fn main() {
    eprintln!("The desktop launcher requires macOS or Windows.");
    std::process::exit(1);
}

#[cfg(any(target_os = "macos", windows))]
fn main() -> std::io::Result<()> {
    launcher::run()
}

#[cfg(any(target_os = "macos", windows))]
mod launcher {
    #[cfg(target_os = "macos")]
    mod health;
    mod persistence;
    use futures_util::{SinkExt, StreamExt};
    use muster_agent::codex_writer::IpcIssue;
    use std::{
        ffi::OsString,
        fs,
        io::{self, BufRead, Write},
        path::{Path, PathBuf},
        process::Stdio,
        time::Duration,
    };
    use tokio::process::Command;
    use tokio_tungstenite::{client_async, tungstenite::Message};

    #[cfg(target_os = "macos")]
    fn cli() -> io::Result<PathBuf> {
        Ok("/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex".into())
    }

    #[cfg(windows)]
    fn cli() -> io::Result<PathBuf> {
        muster_platform::signed_codex_cli()
            .ok_or_else(|| io::Error::other("Missing signed desktop CLI"))
    }

    // A socket handshake cannot prove compatibility with the desktop's native
    // tools or Remote. Keep the signed CLI in the original process, with its
    // native transport and parent. Do not even start a second listener.
    fn needs_native_launch(args: &[OsString]) -> bool {
        args.iter().any(|arg| {
            let arg = arg.to_string_lossy();
            arg.contains("codex-app-tools@openai-bundled")
                || arg == "--remote-control"
                || arg.starts_with("--remote-control=")
        })
    }

    fn desktop(args: &[OsString], windows: bool) -> bool {
        let mut rest = args;
        while let [flag, _, tail @ ..] = rest {
            if flag != "-c" && flag != "--config" {
                break;
            }
            rest = tail;
        }
        // Startup policy probes also invoke app-server. They must reach
        // the original CLI unchanged, even when this launcher is selected.
        let has_config = |name: &str| {
            args.windows(2)
                .any(|pair| pair[0] == "-c" && pair[1].to_string_lossy().starts_with(name))
        };
        if !windows && needs_native_launch(args) {
            return false;
        }
        let has_mcp_root = |flag: &str| {
            rest.windows(4).any(|args| {
                args[0] == flag
                    && args[1..3]
                        .iter()
                        .all(|v| !v.is_empty() && !v.as_encoded_bytes().starts_with(b"-"))
                    && (flag != "--mcp-launch-cwd" || args[2].as_encoded_bytes().starts_with(b"/"))
                    && args[3].as_encoded_bytes().starts_with(b"/")
            })
        };
        let platform_match = if windows {
            has_config("features.windows_sandbox_service=")
        } else {
            has_config("features.secret_auth_storage=")
                || (has_config("features.statsig_gates=")
                    && has_mcp_root("--plugin-mcp-launch-cwd")
                    && has_mcp_root("--mcp-launch-cwd")
                    && !has_config("features.windows_sandbox_service="))
        };
        matches!(rest, [cmd, first, ..] if cmd == "app-server" && first == "--analytics-default-enabled")
            && has_config("features.code_mode_host=")
            && platform_match
            && !args.iter().any(|a| {
                a == "--stdio"
                    || a == "--print-startup-config"
                    || a.to_string_lossy().starts_with("--listen")
            })
    }

    fn passthrough(cli: &Path, args: &[OsString]) -> io::Result<()> {
        let mut cmd = std::process::Command::new(cli);
        cmd.args(args)
            .env_remove("CODEX_CLI_PATH")
            .env_remove("CODEX_APP_RUNTIME_CLI_PATH");
        #[cfg(target_os = "macos")]
        {
            use std::os::unix::process::CommandExt;
            Err(cmd.exec())
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            std::process::exit(cmd.creation_flags(0x08000000).status()?.code().unwrap_or(1))
        }
    }

    #[cfg(target_os = "macos")]
    fn owner_lock(dir: &Path) -> io::Result<fs::File> {
        use std::fs::DirBuilder;
        use std::os::unix::fs::{DirBuilderExt, MetadataExt};
        if !dir.exists() {
            DirBuilder::new().mode(0o700).create(dir)?
        }
        let meta = fs::symlink_metadata(dir)?;
        // SAFETY: geteuid has no preconditions.
        if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
            return Err(io::Error::other("Private directory required"));
        }
        use std::os::fd::AsRawFd;
        let lock = fs::File::open(dir)?;
        // SAFETY: lock owns the descriptor and unlocks it on close.
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(lock)
    }

    #[cfg(windows)]
    fn owner_lock(dir: &Path) -> io::Result<fs::File> {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
        if !dir.exists() {
            muster_local::create_private_directory(dir)?;
        }
        // The provider also validates the DACL before binding the socket.
        let meta = fs::symlink_metadata(dir)?;
        if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("Private directory required"));
        }
        fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(dir.join("owner.lock"))
    }

    fn prepare() -> io::Result<(fs::File, PathBuf)> {
        let home =
            muster_agent::codex::home().ok_or_else(|| io::Error::other("Missing Codex home"))?;
        let dir = home.join("muster-desktop");
        let path = dir.join("owner.sock");
        if !path.is_absolute()
            || path
                .to_str()
                .is_none_or(|s| s.len() >= if cfg!(windows) { 108 } else { 104 })
        {
            return Err(io::Error::other("Invalid local socket path"));
        }
        let lock = owner_lock(&dir)?;
        Ok((lock, path))
    }

    // Diagnostic classification only. Never expand the interception allowlist.
    #[cfg(target_os = "macos")]
    fn unfamiliar_launch(args: &[OsString]) -> bool {
        args.windows(2)
            .any(|p| p[0] == "app-server" && p[1] == "--analytics-default-enabled")
            && !args.iter().any(|a| {
                a == "--print-startup-config"
                    || a == "--stdio"
                    || a.to_string_lossy().starts_with("--listen")
            })
    }

    pub fn run() -> io::Result<()> {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        if let [flag, action] = args.as_slice()
            && flag == "--muster-ipc"
        {
            persistence::manage(action)?;
            #[cfg(target_os = "macos")]
            if action == "status" {
                health::status()?;
            }
            return Ok(());
        }
        let cli = cli()?;
        if !desktop(&args, cfg!(windows)) {
            #[cfg(target_os = "macos")]
            if unfamiliar_launch(&args)
                && let Ok((_lock, path)) = prepare()
            {
                let issue = if needs_native_launch(&args) {
                    IpcIssue::NativeDesktop
                } else {
                    IpcIssue::Launch
                };
                health::note(&path, Some(issue));
            }
            return passthrough(&cli, &args);
        }
        let Ok((_lock, path)) = prepare() else {
            // No child or input yet. Keep a regular desktop usable.
            eprintln!(
                "Muster desktop IPC unavailable. {}",
                IpcIssue::PrivateDirectory.reason()
            );
            return passthrough(&cli, &args);
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let mut startup = Some(IpcIssue::Listener);
        let result = rt.block_on(serve(&path, &cli, &args, &mut startup));
        if let Some(issue) = startup {
            // The listener has exited, and no reader has touched stdin.
            #[cfg(target_os = "macos")]
            health::note(&path, Some(issue));
            #[cfg(windows)]
            eprintln!("Muster desktop IPC unavailable. {}", issue.reason());
            drop(rt);
            drop(_lock);
            return passthrough(&cli, &args);
        }
        result
    }

    #[cfg(target_os = "macos")]
    async fn termination() -> io::Result<()> {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        tokio::select! {_=term.recv()=>Ok(()),_=interrupt.recv()=>Ok(())}
    }
    #[cfg(windows)]
    async fn termination() -> io::Result<()> {
        std::future::pending().await
    }

    async fn serve(
        path: &Path,
        cli: &Path,
        args: &[OsString],
        startup: &mut Option<IpcIssue>,
    ) -> io::Result<()> {
        let mut command = Command::new(cli);
        #[cfg(windows)]
        command.creation_flags(0x08000000);
        let mut child = command
            .args(args)
            .env_remove("CODEX_APP_RUNTIME_CLI_PATH")
            .env_remove("CODEX_CLI_PATH")
            .arg("--listen")
            .arg(format!("unix://{}", path.display()))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let pid = child.id().ok_or_else(|| io::Error::other("No child"))?;
        let result = tokio::select! {
            status = child.wait() => return if status?.success(){Ok(())}else{Err(io::Error::other("App server stopped"))},
            r = termination() => { *startup = None; r },
            r = relay(path, pid, startup) => r,
        };
        // Only stop the process started above. Never terminate another daemon.
        if child.try_wait()?.is_none() {
            #[cfg(windows)]
            child.kill().await?;
            #[cfg(target_os = "macos")]
            {
                // SAFETY: the unreaped direct child's pid cannot yet be reused.
                unsafe {
                    libc::kill(pid as libc::pid_t, libc::SIGTERM);
                }
                if tokio::time::timeout(Duration::from_secs(4), child.wait())
                    .await
                    .is_err()
                {
                    child.kill().await?;
                }
            }
        }
        result
    }

    async fn relay(path: &Path, pid: u32, startup: &mut Option<IpcIssue>) -> io::Result<()> {
        let stream = tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                if let Some((stream, peer)) = muster_agent::codex_writer::connect_owner(path).await
                {
                    if peer != pid {
                        *startup = Some(IpcIssue::Identity);
                        return Err(io::Error::other("Unexpected app-server peer"));
                    }
                    break Ok(stream);
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .map_err(io::Error::other)??;
        *startup = Some(IpcIssue::Handshake);
        let (mut socket, _) = tokio::time::timeout(
            Duration::from_secs(2),
            client_async("ws://localhost/rpc", stream),
        )
        .await
        .map_err(io::Error::other)?
        .map_err(io::Error::other)?;
        #[cfg(target_os = "macos")]
        {
            // A second client must be able to join this same desktop listener.
            if let Err(issue) = muster_agent::codex_writer::probe(path, move |peer| {
                peer == pid && health::signed(peer)
            })
            .await
            {
                *startup = Some(issue);
                return Err(io::Error::other(issue.reason().english));
            }
            health::note(path, None);
        }
        // Permanent handoff. Even an immediate disconnect must never replay input.
        *startup = None;
        let (tx, mut rx) = tokio::sync::mpsc::channel(4);
        std::thread::spawn(move || {
            for line in io::stdin().lock().lines() {
                let Ok(line) = line else { break };
                if tx.blocking_send(line).is_err() {
                    break;
                }
            }
        });
        let mut out = io::stdout().lock();
        loop {
            tokio::select! {
                msg=rx.recv()=>match msg {
                    Some(line) => socket.send(Message::text(line)).await.map_err(io::Error::other)?,
                    None => return Ok(()),
                },
                frame=socket.next()=>match frame {
                    Some(Ok(Message::Text(json))) if !json.contains(['\r','\n']) => {
                        writeln!(out,"{json}")?;
                        out.flush()?;
                    }
                    Some(Ok(Message::Ping(_) | Message::Pong(_)))=>socket.flush().await.map_err(io::Error::other)?,
                    _=>return Err(io::Error::other("App-server connection ended")),
                },
            }
        }
    }

    #[test]
    fn owner_lock_is_exclusive_until_the_owner_exits() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("private");
        let first = owner_lock(&path).unwrap();
        assert!(owner_lock(&path).is_err());
        drop(first);
        assert!(owner_lock(&path).is_ok());
    }

    #[test]
    fn mac_desktop_without_optional_storage_still_shares_its_writer() {
        let command = "-c features.code_mode_host=true app-server --analytics-default-enabled -c features.statsig_gates=true --plugin-mcp-launch-cwd fixture@local test /fixture/plugins --mcp-launch-cwd test /fixture/bin /fixture/tools";
        let matches = |s: &str, windows| {
            desktop(
                &s.split_whitespace().map(OsString::from).collect::<Vec<_>>(),
                windows,
            )
        };
        assert!(matches(command, false));
        assert!(!matches(command, true));
        for extra in [
            "--stdio",
            "--print-startup-config",
            "--listen unix://",
            "--listen=off",
            "-c features.windows_sandbox_service=true",
        ] {
            assert!(!matches(&format!("{command} {extra}"), false));
        }
        for missing in [
            "-c features.statsig_gates=true",
            "--plugin-mcp-launch-cwd fixture@local test /fixture/plugins",
            "--mcp-launch-cwd test /fixture/bin /fixture/tools",
            "fixture@local",
            "/fixture/bin",
            "/fixture/plugins",
            "/fixture/tools",
        ] {
            assert!(!matches(&command.replace(missing, ""), false));
        }
    }

    #[test]
    fn native_tools_and_remote_preserve_the_desktop_transport() {
        let runtime = "-c features.code_mode_host=true app-server --analytics-default-enabled -c features.statsig_gates=true";
        let tools = concat!(
            "plugins.codex-app-tools@openai-bundled",
            ".mcp_servers.codex_app.enabled=true"
        );
        let storage = "-c features.secret_auth_storage=true";
        let roots = "--plugin-mcp-launch-cwd suite plugin /fixture/plugins --mcp-launch-cwd repl /fixture/bin /fixture/tools";
        for command in [
            format!("{runtime} -c {tools}"),
            format!("{runtime} {storage} -c {tools} {roots}"),
            format!("{runtime} --config {tools} {roots}"),
            format!("{runtime} {storage} --config={tools}"),
            format!("{runtime} {storage} --remote-control"),
        ] {
            let args: Vec<_> = command.split_whitespace().map(OsString::from).collect();
            assert!(needs_native_launch(&args));
            assert!(!desktop(&args, false));
            #[cfg(target_os = "macos")]
            assert!(unfamiliar_launch(&args));
        }
        let win = format!("{runtime} -c features.windows_sandbox_service=true -c {tools}");
        assert!(desktop(
            &win.split_whitespace()
                .map(OsString::from)
                .collect::<Vec<_>>(),
            true
        ));
    }

    #[test]
    fn intercepts_only_the_desktop_stdio_command() {
        let accepts = |s: &str| {
            desktop(
                &s.split_whitespace().map(OsString::from).collect::<Vec<_>>(),
                false,
            )
        };
        let runtime = "-c features.code_mode_host=true app-server --analytics-default-enabled -c features.secret_auth_storage=true";
        assert!(accepts(runtime));
        let win = runtime.replace("secret_auth_storage", "windows_sandbox_service");
        let accepts_windows = |s: &str| {
            desktop(
                &s.split_whitespace().map(OsString::from).collect::<Vec<_>>(),
                true,
            )
        };
        assert!(accepts_windows(&win));
        assert!(!accepts_windows(runtime));
        assert!(!accepts(&win));
        for probe in ["--stdio", "--print-startup-config", "--listen=off"] {
            assert!(!accepts_windows(&format!("{win} {probe}")));
        }
        assert!(!accepts(&format!("{runtime} --print-startup-config")));
        assert!(!accepts(&format!("{runtime} --listen unix://")));
        assert!(!accepts(
            "-c features.code_mode_host=true app-server --analytics-default-enabled"
        ));
        for line in [
            "app-server proxy",
            "app-server daemon version",
            "exec-server",
            "--version",
            "app-server --analytics-default-enabled --listen unix://",
            "exec app-server --analytics-default-enabled",
        ] {
            assert!(!accepts(line));
        }
    }
}
