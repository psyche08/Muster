//! Optional macOS launcher. Keep the desktop's line-oriented client and
//! put only its own app-server on a private Unix socket (ADR 0476).
#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("The desktop launcher requires macOS.");
    std::process::exit(1);
}

#[cfg(target_os = "macos")]
fn main() -> std::io::Result<()> {
    mac::run()
}

#[cfg(target_os = "macos")]
mod mac {
    use futures_util::{SinkExt, StreamExt};
    use std::{
        ffi::OsString,
        fs::{self, DirBuilder},
        io::{self, BufRead, Write},
        os::unix::{
            fs::{DirBuilderExt, MetadataExt},
            process::CommandExt,
        },
        path::Path,
        process::Stdio,
        time::Duration,
    };
    use tokio::{
        net::UnixStream,
        process::Command,
        signal::unix::{SignalKind, signal},
    };
    use tokio_tungstenite::{client_async, tungstenite::Message};

    const CLI: &str =
        "/Applications/ChatGPT.app/Contents/Resources/codex-cli/CodexCLI.app/Contents/MacOS/codex";

    fn desktop(args: &[OsString]) -> bool {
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
        matches!(rest, [cmd, first, ..] if cmd == "app-server" && first == "--analytics-default-enabled")
            && has_config("features.code_mode_host=")
            && has_config("features.secret_auth_storage=")
            && !args.iter().any(|a| {
                a == "--stdio"
                    || a == "--print-startup-config"
                    || a.to_string_lossy().starts_with("--listen")
            })
    }

    pub fn run() -> io::Result<()> {
        let args: Vec<_> = std::env::args_os().skip(1).collect();
        if !desktop(&args) {
            return Err(std::process::Command::new(CLI)
                .args(args)
                .env_remove("CODEX_CLI_PATH")
                .exec());
        }
        let home =
            muster_agent::codex::home().ok_or_else(|| io::Error::other("Missing Codex home"))?;
        let dir = home.join("muster-desktop");
        if !dir.exists() {
            DirBuilder::new().mode(0o700).create(&dir)?
        }
        let meta = fs::symlink_metadata(&dir)?;
        // SAFETY: geteuid has no preconditions.
        if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
            return Err(io::Error::other("Private directory required"));
        }
        let lock = fs::File::open(&dir)?;
        lock.try_lock()
            .map_err(|_| io::Error::other("Desktop owner already running"))?;
        let path = dir.join("owner.sock");
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        rt.block_on(serve(&path, args))
    }

    async fn serve(path: &Path, args: Vec<OsString>) -> io::Result<()> {
        let mut term = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        let mut child = Command::new(CLI)
            .args(args)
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
            _ = term.recv() => Ok(()),
            _ = interrupt.recv() => Ok(()),
            r = relay(path, pid) => r,
        };
        // Only stop the process started above. Never terminate another daemon.
        if child.try_wait()?.is_none() {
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
        result
    }

    async fn relay(path: &Path, pid: u32) -> io::Result<()> {
        let stream = tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                if let Ok(s) = UnixStream::connect(path).await {
                    break s;
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .map_err(io::Error::other)?;
        let stream = stream.into_std()?;
        if !muster_agent::codex_writer::is_child(&stream, pid) {
            return Err(io::Error::other("Unexpected app-server peer"));
        }
        let (mut socket, _) = client_async("ws://localhost/rpc", UnixStream::from_std(stream)?)
            .await
            .map_err(io::Error::other)?;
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
    fn intercepts_only_the_desktop_stdio_command() {
        let accepts =
            |s: &str| desktop(&s.split_whitespace().map(OsString::from).collect::<Vec<_>>());
        let runtime = "-c features.code_mode_host=true app-server --analytics-default-enabled -c features.secret_auth_storage=true";
        assert!(accepts(runtime));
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
