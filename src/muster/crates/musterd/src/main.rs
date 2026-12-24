//! musterd: run until told to stop.

use std::path::PathBuf;

use clap::Parser;
use musterd::{Daemon, DaemonConfig, parse_kind};

/// Whether this build pins the device kind to `server` (ADR 0003): a
/// release Linux daemon is controlled only and signs with the TPM. The
/// `linux-test-device` feature lifts both, for tests and CI only.
const CONTROLLED_ONLY: bool = cfg!(all(
    target_os = "linux",
    not(target_env = "ohos"),
    not(feature = "linux-test-device")
));

const DEFAULT_KIND: &str = if CONTROLLED_ONLY { "server" } else { "desktop" };
/// Past this size `musterd.log` becomes `musterd.log.1`. A busy desktop
/// writes a few MiB a day, so the pair holds about a week and a half.
const DAEMON_LOG_LIMIT: u64 = 16 << 20;

#[derive(Parser, Debug)]
#[command(name = "musterd", about = "Muster device daemon")]
struct Args {
    /// Resume the installed Windows node only with this enrolled full device ID.
    #[cfg(windows)]
    #[arg(long, value_parser = muster_core::DeviceId::from_hex, conflicts_with_all = ["dir", "socket", "relay", "name", "kind", "authorized_keys", "loopback"])]
    resume_existing_device: Option<muster_core::DeviceId>,
    /// State directory (store + socket). Default: $MUSTER_DIR, else the
    /// platform's per-user location (macOS: ~/Library/Application Support/Muster)
    #[arg(long)]
    dir: Option<PathBuf>,
    /// Log to a file in the platform's log directory (macOS:
    /// ~/Library/Logs/Muster/musterd.log, with the previous 16 MiB in
    /// musterd.log.1) instead of stderr; for launchd
    #[arg(long)]
    log: bool,
    /// Unix socket path (default <dir>/musterd.sock)
    #[arg(long)]
    socket: Option<PathBuf>,
    /// UDP bind address for the link
    #[arg(long, default_value = "0.0.0.0:0")]
    bind: std::net::SocketAddr,
    /// Relay: host:port (QUIC + TLS; a loopback address is a plain-UDP test
    /// relay); remembered once given
    #[arg(long)]
    relay: Option<String>,
    /// Device name (remembered once given)
    #[arg(long, default_value = "")]
    name: String,
    /// desktop | phone | server. Linux is always `server`: a controlled-only
    /// device that serves and never acts on other devices (ADR 0003).
    #[arg(long, default_value = DEFAULT_KIND)]
    kind: String,
    /// Bring up the vnet TUN (needs CAP_NET_ADMIN on Linux)
    #[arg(long, default_value_t = CONTROLLED_ONLY || cfg!(any(target_os = "macos",windows)))]
    vnet: bool,
    /// Disable the virtual interface even on platforms that enable it by default.
    #[arg(long)]
    no_vnet: bool,
    #[arg(long)]
    no_agent: bool,
    /// Keep the agent service to local sessions: no listing of the
    /// providers' cloud sessions with the credentials their CLIs keep here.
    #[arg(long)]
    no_cloud: bool,
    /// Offer terminals: "auto" (macOS native apps, Windows Terminal, PTY outside macOS, and tmux where available for non-root macOS/Linux users), "iterm2", "ghostty", "tmux", "pty" or "off"
    #[arg(long, default_value = "auto")]
    terminal: String,
    /// Retire a legacy Muster-managed SSH key file (use ssh-authorized-key for new logins)
    #[arg(long)]
    authorized_keys: Option<PathBuf>,
    /// Accept loopback candidates (two daemons on one host)
    #[arg(long)]
    loopback: bool,
    /// Upload new log lines, redacted, once an hour to this collector
    /// (ADR 0022). Release builds default to muster-logs-cdn.linsheng.dev; debug
    /// builds upload only when given one. $MUSTER_LOG_UPLOAD sets it too
    /// ("off" turns it off).
    #[arg(long)]
    log_upload_url: Option<String>,
    /// Never upload logs.
    #[arg(long)]
    no_log_upload: bool,
    /// Keep the bundled price catalog: no daily check of the published one
    /// (ADR 0013). $MUSTER_PRICE_REFRESH=off does the same.
    #[arg(long)]
    no_price_refresh: bool,
}

fn main() -> anyhow::Result<()> {
    #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
    muster_platform::signer::prepare_linux_service()?;
    #[cfg(windows)]
    {
        // Internal console modes never initialize the device daemon.
        let mut args = std::env::args_os().skip(1);
        match (args.next().as_deref(), args.next(), args.next()) {
            (Some(mode), None, None) if mode == "--windows-terminal-worker" => {
                return musterd::windows_terminal::worker();
            }
            (Some(mode), Some(nonce), None) if mode == "--windows-terminal-shell" => {
                return tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()?
                    .block_on(musterd::windows_terminal::shell(&nonce.to_string_lossy()));
            }
            _ => {}
        }
    }
    // The AppKit panel bodies (the idle-compaction banner and the Locked Use
    // console cover) are no longer subcommands here. Run from
    // `Contents/MacOS`, each one registered with Launch Services as a second
    // running application under the app's bundle id, which is how the app's
    // windows went missing from the Accessibility API. They are the
    // `muster-panel` helper in `Contents/Helpers` now (ADR 0018).
    //
    // The daemon itself is still registered that way, and with the
    // registration comes a window-server connection whose event queue the
    // window server expects the main thread to read. A main thread parked in
    // `block_on` never reads it, so the window server flags the daemon
    // unresponsive and Activity Monitor shows it "Not Responding". Inside the
    // bundle the runtime moves to its own thread and the main thread serves
    // that queue until the runtime ends the process (ADR 0018).
    //
    // The registration also lets Launch Services deliver "open Muster" to the
    // daemon instead of the app, which then showed no window. The main thread
    // hands those requests to the app (ADR 0018).
    #[cfg(target_os = "macos")]
    if let Some(events) = muster_platform::macos::events::AppEvents::take() {
        let setup = MainThread {
            left_the_dock: events.leave_the_dock(),
            hands_launches_to_the_app: events.hand_launches_to_the_app(),
        };
        std::thread::Builder::new()
            .name("musterd-runtime".into())
            // The main thread's size: the daemon's future was sized for it.
            .stack_size(8 << 20)
            .spawn(move || {
                let outcome = std::panic::catch_unwind(move || run_daemon(Some(setup)));
                let code = exit_code(outcome);
                let _ = std::io::Write::flush(&mut std::io::stdout());
                std::process::exit(code);
            })?;
        events.serve();
    }
    run_daemon(None)
}

/// What the main thread set up in AppKit before the runtime started
/// (ADR 0018).
#[derive(Clone, Copy)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct MainThread {
    left_the_dock: bool,
    hands_launches_to_the_app: bool,
}

/// `main_thread` is `None` when the main thread is not serving AppKit events
/// (outside an app bundle, or not macOS).
fn run_daemon(main_thread: Option<MainThread>) -> anyhow::Result<()> {
    tokio::runtime::Runtime::new()?.block_on(run(main_thread))
}

/// The status `main` returning `outcome` would have exited with: Rust prints
/// `Error: {e:?}` and exits 1 for an error, and exits 101 after a panic, whose
/// message the panic hook has already printed.
#[cfg(target_os = "macos")]
fn exit_code(outcome: std::thread::Result<anyhow::Result<()>>) -> i32 {
    match outcome {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => {
            eprintln!("Error: {e:?}");
            1
        }
        Err(_) => 101,
    }
}

async fn run(main_thread: Option<MainThread>) -> anyhow::Result<()> {
    let args = Args::parse();
    #[cfg(windows)]
    if args.resume_existing_device.is_some() {
        // File logging opens a user-profile path before Daemon::start.
        if args.log {
            muster_platform::require_ordinary_user()?;
        }
        anyhow::ensure!(
            std::env::var_os("MUSTER_DIR").is_none(),
            "resuming requires the installed account profile; unset MUSTER_DIR"
        );
    }
    let mut logger =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"));
    if args.log {
        let dir = muster_paths::log_dir()
            .ok_or_else(|| anyhow::anyhow!("no log directory: set HOME or MUSTER_DIR"))?;
        #[cfg(windows)]
        let create_dir = args.resume_existing_device.is_none();
        #[cfg(not(windows))]
        let create_dir = true;
        if create_dir {
            std::fs::create_dir_all(&dir)?;
        }
        // Kept to two files (ADR 0022); env_logger writes one record per
        // call, so a record never spans them.
        let file = muster_paths::RotatingFile::open(dir.join("musterd.log"), DAEMON_LOG_LIMIT)?;
        logger.target(env_logger::Target::Pipe(Box::new(file)));
    }
    logger.init();
    // The launcher's RUST_LOG decides what the log keeps, over the "info"
    // default. Say so in the log itself when it hides the INFO lines a
    // diagnosis reads (ADR 0005): a Windows daemon started by hand once
    // logged warnings only, with nothing to say why.
    if let Some(level) = quieter_than_info(log::max_level()) {
        log::log!(
            level,
            "RUST_LOG={:?} keeps INFO lines out of this log",
            std::env::var("RUST_LOG").unwrap_or_default()
        );
    }
    // The Dock tile went in `main`, before the runtime started: the
    // prohibited activation policy is recorded as `BackgroundOnly`, which has
    // no tile (archived ADR 0132's outcome, now through AppKit; ADR 0018). A refusal is
    // logged rather than fatal, as before. So is a reopen handler that could
    // not be installed (ADR 0018): the daemon runs, and opening Muster while
    // no app process runs shows no window, as before.
    if let Some(main_thread) = main_thread {
        if main_thread.left_the_dock {
            log::info!("main thread serving window-server events; out of the Dock");
        } else {
            log::warn!(
                "main thread serving window-server events; could not leave the Dock: \
                 setActivationPolicy(prohibited) was refused"
            );
        }
        if main_thread.hands_launches_to_the_app {
            log::info!("reopen requests and URLs that reach the daemon go to the app");
        } else {
            log::warn!("could not install the reopen and URL handlers; they stay with the daemon");
        }
    }
    let dir = args
        .dir
        .or_else(muster_paths::state_dir)
        .ok_or_else(|| anyhow::anyhow!("no --dir and no HOME"))?;
    let mut config = DaemonConfig::new(dir);
    #[cfg(windows)]
    {
        config.resume_existing_device = args.resume_existing_device;
    }
    config.socket = args.socket;
    config.bind = args.bind;
    config.relay = args.relay;
    config.name = args.name;
    config.kind = parse_kind(&args.kind)
        .ok_or_else(|| anyhow::anyhow!("--kind must be desktop, phone or server"))?;
    if CONTROLLED_ONLY {
        anyhow::ensure!(
            config.kind == muster_core::DeviceKind::Server,
            "--kind {}: a Linux device is always a controlled-only server",
            args.kind
        );
        config.fixed_kind = Some(muster_core::DeviceKind::Server);
    }
    config.vnet = args.vnet && !args.no_vnet;
    config.allow_loopback = args.loopback;
    if args.no_agent {
        config.agent = None;
    }
    // Orca's sessions are read where this Mac keeps them, and controlled
    // whenever its runtime answers: there is no owner's switch (ADR 0011).
    if let Some(agent) = config.agent.as_mut() {
        agent.orca.home = muster_agent::orca_ide::store::home();
        if let (Some(orca), Some(home)) = (&agent.orca.home, std::env::home_dir()) {
            let root = home.join(".orca");
            agent.orca_codex_home =
                separate_agent_dir(root.join("codex"), agent.codex_home.as_deref());
            // The managed runtime may override the terminal shell's CODEX_HOME.
            let runtime = orca.join("codex-runtime-home/home");
            agent.orca_runtime_codex_home =
                separate_agent_dir(runtime.clone(), agent.codex_home.as_deref()).filter(|path| {
                    path == &runtime
                        && agent.orca_codex_home.as_ref().is_none_or(|private| {
                            !path.starts_with(private) && !private.starts_with(path)
                        })
                });
            // Shell-selected homes do not appear in the Orca settings document.
            let claude = muster_agent::orca_ide::launch_env::claude_config_dir(orca)
                .unwrap_or_else(|e| {
                    log::warn!("Orca's Claude Code launch settings are unreadable: {e}");
                    None
                })
                .unwrap_or_else(|| root.join("claude"));
            agent.orca_claude_home = separate_agent_dir(claude, agent.claude_home.as_deref());
        }
    }
    // Composer suggestions (ADR 0010): one temporary Codex or Claude fork
    // per completed turn of a watched desktop session. The daemon reads
    // Claude Desktop's own suggestion first when it safely can (ADR 0007).
    if let Some(agent) = config.agent.as_mut() {
        agent.predictor = Some(std::sync::Arc::new(
            muster_agent::prediction::Providers::default(),
        ));
    }
    config.cloud = !args.no_cloud;
    #[cfg(any(
        target_os = "macos",
        all(target_os = "linux", not(target_env = "ohos"))
    ))]
    let local_tmux = || {
        muster_terminal::tmux::Standalone::local(&config.dir)
            .map(muster_terminal::TerminalKind::StandaloneTmux)
    };
    config.terminal = match args.terminal.as_str() {
        #[cfg(any(
            target_os = "macos",
            all(target_os = "linux", not(target_env = "ohos"))
        ))]
        "tmux" => Some(local_tmux().ok_or_else(|| {
            anyhow::anyhow!("tmux requires an installed executable and a non-root account")
        })?),
        "off" => None,
        "iterm2" => Some(muster_terminal::TerminalKind::Iterm2(
            muster_terminal::TerminalConfig::default(),
        )),
        "pty" => Some(muster_terminal::TerminalKind::Pty(
            muster_terminal::pty::PtyConfig::default(),
        )),
        #[cfg(target_os = "macos")]
        "ghostty" => Some(musterd::ghostty::ghostty()),
        #[cfg(target_os = "macos")]
        "auto" => {
            let mut hosts = musterd::ghostty::auto().into_iter().chain(local_tmux());
            let primary = hosts.next();
            config.additional_terminals = hosts.collect();
            primary
        }
        #[cfg(not(target_os = "macos"))]
        "auto" => {
            #[cfg(all(target_os = "linux", not(target_env = "ohos")))]
            config.additional_terminals.extend(local_tmux());
            #[cfg(windows)]
            config
                .additional_terminals
                .push(musterd::windows_terminal::adapter(std::env::current_exe()?));
            Some(muster_terminal::TerminalKind::Pty(
                muster_terminal::pty::PtyConfig::default(),
            ))
        }
        other => anyhow::bail!("--terminal {other:?}: auto, iterm2, ghostty, tmux, pty or off"),
    };
    config.authorized_keys = args.authorized_keys;
    config.log_upload = log_upload_url(
        args.log_upload_url,
        args.no_log_upload,
        std::env::var("MUSTER_LOG_UPLOAD").ok(),
        !cfg!(debug_assertions),
    );
    // A daily check of the published price catalog (ADR 0013);
    // `MUSTER_PRICE_REFRESH=off` keeps the bundled one.
    config.price_refresh = !args.no_price_refresh
        && !std::env::var("MUSTER_PRICE_REFRESH")
            .is_ok_and(|v| matches!(v.trim(), "off" | "0" | "false" | "no"));
    // Problem reports go to the collector beside the log uploads (ADR 0022):
    // $MUSTER_REPORT_URL, else the production collector in a release build.
    config.report_url = match std::env::var("MUSTER_REPORT_URL") {
        Ok(url) if matches!(url.trim(), "off" | "0" | "false" | "no") => None,
        Ok(url) if !url.trim().is_empty() => Some(url.trim().to_string()),
        _ => (!cfg!(debug_assertions)).then(|| muster_logs::report::DEFAULT_URL.to_string()),
    };
    // Keyboard-and-mouse sharing with the macOS input adapter (ADR 0017); a
    // daemon on another system, or one that does not listen, ignores it.
    config.desk = true;
    let daemon = Daemon::start(config).await?;
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
        tokio::select! {
            _ = ctrl_c => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        ctrl_c.await?;
    }
    log::info!("musterd stopping");
    daemon.shutdown().await;
    Ok(())
}

/// Do not give a second identity to the desktop store or a nested folder.
fn separate_agent_dir(dir: PathBuf, own: Option<&std::path::Path>) -> Option<PathBuf> {
    // The Settings switch can create these roots after musterd starts.
    // watch_homes watches a parent or polls until the directory appears.
    let dir = match dir.symlink_metadata() {
        Ok(m) if m.is_dir() || m.is_symlink() => {
            std::fs::canonicalize(dir).ok().filter(|p| p.is_dir())?
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => dir,
        _ => return None,
    };
    if let Some(own) = own {
        let primary = std::fs::canonicalize(own).unwrap_or_else(|_| own.to_owned());
        if dir.starts_with(&primary) || primary.starts_with(&dir) {
            return None;
        }
    }
    Some(dir)
}

/// Where logs go: the flag, else `$MUSTER_LOG_UPLOAD`, else the production
/// collector in a release build. `--no-log-upload` or "off" (0, false, no)
/// in the variable turns it off.
fn log_upload_url(
    flag: Option<String>,
    off: bool,
    env: Option<String>,
    release: bool,
) -> Option<String> {
    let env = env.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let env_off = env.as_deref().is_some_and(|v| {
        matches!(
            v.to_ascii_lowercase().as_str(),
            "off" | "0" | "false" | "no"
        )
    });
    if off || env_off {
        return None;
    }
    flag.or(env)
        .or_else(|| release.then(|| muster_logs::wire::DEFAULT_URL.to_string()))
}

/// The level to say the log is quieter than INFO at, when it is and still
/// writes something: its own most verbose level, so the line is kept.
fn quieter_than_info(max: log::LevelFilter) -> Option<log::Level> {
    if max >= log::LevelFilter::Info {
        return None;
    }
    max.to_level()
}

#[cfg(test)]
mod log_level_tests {
    use super::quieter_than_info;
    use log::{Level, LevelFilter};

    #[test]
    fn a_log_quieter_than_info_says_so_at_a_level_it_keeps() {
        assert_eq!(quieter_than_info(LevelFilter::Trace), None);
        assert_eq!(quieter_than_info(LevelFilter::Info), None);
        assert_eq!(quieter_than_info(LevelFilter::Warn), Some(Level::Warn));
        assert_eq!(quieter_than_info(LevelFilter::Error), Some(Level::Error));
        assert_eq!(quieter_than_info(LevelFilter::Off), None);
    }
}

#[cfg(test)]
mod upload_tests {
    use super::log_upload_url;

    #[test]
    fn release_builds_upload_unless_told_not_to() {
        let url = Some(muster_logs::wire::DEFAULT_URL.to_string());
        assert_eq!(log_upload_url(None, false, None, true), url);
        assert_eq!(log_upload_url(None, false, None, false), None);
        assert_eq!(log_upload_url(None, true, None, true), None);
        for off in ["off", "0", "FALSE", " no "] {
            assert_eq!(log_upload_url(None, false, Some(off.into()), true), None);
        }
        let local = Some("http://127.0.0.1:9180/v1/logs".to_string());
        assert_eq!(log_upload_url(None, false, local.clone(), false), local);
        assert_eq!(
            log_upload_url(local.clone(), false, Some("".into()), false),
            local
        );
        assert_eq!(log_upload_url(local, false, Some("off".into()), true), None);
    }
}

#[cfg(test)]
#[test]
fn virtual_interface_boot_default_and_opt_out() {
    let default = Args::try_parse_from(["musterd"]).unwrap();
    assert_eq!(
        default.vnet,
        CONTROLLED_ONLY || cfg!(any(target_os = "macos", windows))
    );
    let disabled = Args::try_parse_from(["musterd", "--no-vnet"]).unwrap();
    assert!(disabled.no_vnet);
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::exit_code;

    #[test]
    fn exits_as_main_returning_the_outcome_would() {
        assert_eq!(exit_code(Ok(Ok(()))), 0);
        assert_eq!(exit_code(Ok(Err(anyhow::anyhow!("no --dir")))), 1);
        assert_eq!(exit_code(Err(Box::new("a panic"))), 101);
    }
}
