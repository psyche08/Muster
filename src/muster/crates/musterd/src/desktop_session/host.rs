use super::engine::*;
use crate::{Daemon, Error};
use muster_core::DeviceId;
use muster_net::remote_desktop::{
    Access, Handler, Session,
    gamestream::{self, EnginePorts},
};
use std::{
    future::Future,
    path::Path,
    pin::Pin,
    process::Stdio,
    sync::{Arc, Weak},
    time::Duration,
};
#[cfg(target_os = "macos")]
use tokio::io::AsyncReadExt;
use tokio::{
    io::AsyncWriteExt,
    process::Command,
    time::{sleep, timeout},
};

#[cfg(windows)]
pub(super) const CAPTURE_HOST: &str = "Sunshine/muster-stream-host.exe";
#[cfg(target_os = "macos")]
pub(super) const CAPTURE_HOST: &str = "muster-stream-host";

/// The Mac console as a Remote viewer may see it (ADR 0016).
#[cfg(target_os = "macos")]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Console {
    /// The privacy cover is up, Locked Use works for someone, or the
    /// session is not on the console: no viewer may see it.
    Covered,
    /// This Mac's own standing unlock (ADR 0004) holds the console unlocked
    /// under the cover. A viewer is admitted only to end it and wait for its
    /// relock; it never sees this desktop.
    Standing,
    /// The ordinary console session, locked or not.
    Session { locked: bool },
}

/// ScreenCaptureKit follows the Mac console through one local unlock. The
/// Locked Use cover counts as a cover like the privacy cover: the desktop
/// unlocked under it is never streamed (ADR 0016).
#[cfg(target_os = "macos")]
fn console(daemon: &Daemon) -> Console {
    if daemon.covered() {
        return Console::Covered;
    }
    match daemon.locked_use.holding() {
        Some(true) => return Console::Standing,
        Some(false) => return Console::Covered,
        None => {}
    }
    muster_platform::macos::lock::session_state()
        .filter(|s| s.on_console && s.login_done)
        .map_or(Console::Covered, |s| Console::Session {
            locked: s.screen_locked,
        })
}

/// How long a viewer admitted onto the standing unlock waits for its relock,
/// inside the viewer's own wait for the host's reply.
#[cfg(target_os = "macos")]
const STANDING_RELOCK: Duration = Duration::from_secs(40);

/// How long the host waits for a sleeping display to wake for capture.
#[cfg(target_os = "macos")]
const DISPLAY_WAKE: Duration = Duration::from_secs(5);

/// Capture needs an awake display: while every display sleeps the engine
/// finds no active display and refuses to start (ADR 0016). Wake one with
/// declared remote user activity, as Locked Use does for its lock screen,
/// and name the reason when none comes up. The engine keeps its own display
/// assertion once it streams; nothing here keeps the Mac awake after that.
#[cfg(target_os = "macos")]
async fn wake_display() -> Result<(), Error> {
    use muster_platform::macos::remote_display::{Wake, displays};
    let before = displays();
    if before.capturable() {
        return Ok(());
    }
    if before.online == 0 {
        return Err(unavailable("no display is connected for capture"));
    }
    let _wake = Wake::declare().map_err(|e| unavailable(format!("cannot wake a display: {e}")))?;
    let started = tokio::time::Instant::now();
    loop {
        sleep(Duration::from_millis(100)).await;
        let now = displays();
        if now.capturable() {
            log::info!(
                "Desktop session: woke {} of {} displays for capture in {} ms",
                now.active,
                now.online,
                started.elapsed().as_millis()
            );
            return Ok(());
        }
        if started.elapsed() >= DISPLAY_WAKE {
            return Err(unavailable(format!(
                "all {} displays stayed asleep for {} s",
                now.online,
                DISPLAY_WAKE.as_secs()
            )));
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) type IdleHost = super::idle::IdleSlot<HostProcess>;

pub(crate) struct HostProcess {
    #[cfg(windows)]
    _job: std::os::windows::io::OwnedHandle,
    pub(super) ports: EnginePorts,
    directory: tempfile::TempDir,
    pub(super) engine: Arc<Engine>,
    owner: tokio::process::ChildStdin,
    status: tokio::process::ChildStdout,
}

#[cfg(target_os = "macos")]
impl HostProcess {
    async fn reset(mut self) -> Option<Self> {
        self.owner.write_all(b"P").await.ok()?;
        if timeout(Duration::from_secs(10), self.status.read_u8())
            .await
            .ok()?
            .ok()?
            != b'I'
        {
            return None;
        }
        // The dormant image has no credentials. Remove the old TLS files too.
        for name in ["host.key", "host.pem"] {
            std::fs::remove_file(self.directory.path().join(name)).ok()?;
        }
        Some(self)
    }
}

// Dropping the broker future also runs this path on a transport disconnect.
#[cfg(target_os = "macos")]
struct ActiveHost<'a> {
    host: &'a Host,
    process: Option<HostProcess>,
    /// The desktop slot, released only once this engine is parked or gone,
    /// so the next engine never races it for the fixed ports (ADR 0016).
    slot: Option<tokio::sync::OwnedSemaphorePermit>,
}

#[cfg(target_os = "macos")]
impl Drop for ActiveHost<'_> {
    fn drop(&mut self) {
        let Some(process) = self.process.take() else {
            return;
        };
        let slot = self.slot.take();
        if let Some(daemon) = self.host.daemon.upgrade()
            && !self.host.surface.initially_locked
            && console(&daemon) == (Console::Session { locked: false })
            && self.host.lease.current(&daemon)
        {
            daemon.desktop_idle.park(process.reset());
        } else if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                process.engine.stop().await;
                drop((process, slot));
            });
        }
    }
}

struct ConsoleSurface {
    initially_locked: bool,
    /// Admission ended this Mac's standing unlock (ADR 0016): until this
    /// deadline only the viewer handshake proceeds, and media starts only
    /// once the relocked console has been seen.
    #[cfg(target_os = "macos")]
    relock_until: Option<tokio::time::Instant>,
    #[cfg(target_os = "macos")]
    relocked: std::sync::atomic::AtomicBool,
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    unlocked: tokio_util::sync::CancellationToken,
}

impl ConsoleSurface {
    fn new(initially_locked: bool) -> Self {
        Self {
            initially_locked,
            #[cfg(target_os = "macos")]
            relock_until: None,
            #[cfg(target_os = "macos")]
            relocked: Default::default(),
            unlocked: Default::default(),
        }
    }

    /// The surface for a viewer admitted onto `console`, if it may be.
    #[cfg(target_os = "macos")]
    fn admit(console: Console) -> Option<Self> {
        match console {
            Console::Covered => None,
            Console::Standing => Some(Self {
                relock_until: Some(tokio::time::Instant::now() + STANDING_RELOCK),
                ..Self::new(true)
            }),
            Console::Session { locked } => Some(Self::new(locked)),
        }
    }

    /// Whether the viewer still waits for the standing unlock's relock.
    #[cfg(target_os = "macos")]
    fn relocking(&self) -> bool {
        self.relock_until.is_some() && !self.relocked.load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(target_os = "macos")]
    fn accepts(&self, console: Console) -> bool {
        let locked = match console {
            Console::Covered => return false,
            // Only while waiting, and only until the deadline. A standing
            // unlock seen again after the relock ends the session.
            Console::Standing => {
                return self.relocking()
                    && self
                        .relock_until
                        .is_some_and(|until| tokio::time::Instant::now() < until);
            }
            Console::Session { locked } => locked,
        };
        if self.relocking() {
            // The lease always relocks before it lets the cover go. A
            // console seen unlocked first was not relocked for this viewer.
            if !locked {
                return false;
            }
            self.relocked
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
        if !locked {
            if self.initially_locked {
                self.unlocked.cancel();
            }
            return true;
        }
        self.initially_locked && !self.unlocked.is_cancelled()
    }
}

struct Host {
    surface: ConsoleSurface,
    _admitted: super::occupancy::Admitted,
    #[cfg(windows)]
    console_session: std::sync::OnceLock<u32>,
    daemon: Weak<Daemon>,
    lease: super::permissions::Lease,
    peer: DeviceId,
    stop: tokio_util::sync::CancellationToken,
}
impl Handler for Host {
    fn console_ready(&self) -> bool {
        !self.stop.is_cancelled()
            && self.daemon.upgrade().is_some_and(|d| {
                #[cfg(target_os = "macos")]
                let ready = self.surface.accepts(console(&d));
                // Before binding, this grant permits only the viewer handshake.
                // Media starts after the worker has attested the ordinary desktop.
                #[cfg(windows)]
                let ready = !d.covered()
                    && self.console_session.get().is_none_or(|session| {
                        super::console_worker::physical_id() == Some(*session)
                    });
                self.lease.current(&d) && ready
            })
    }
    fn serve<'a>(
        &'a self,
        _: DeviceId,
        session: &'a mut Session,
    ) -> Pin<Box<dyn Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            if let Err(error) = self.stream(session).await {
                log::info!("Desktop session ended: {error}");
            }
        })
    }
}
impl Host {
    /// A viewer admitted onto the standing unlock starts only on the
    /// relocked console (ADR 0016). Its own console checks end the wait if
    /// the relock does not come in time or a cover rises.
    #[cfg(target_os = "macos")]
    async fn relocked(&self) -> Result<(), Error> {
        if !self.surface.relocking() {
            return Ok(());
        }
        log::info!("Desktop session: waiting for the standing unlock to relock");
        let started = tokio::time::Instant::now();
        loop {
            if !self.console_ready() {
                return Err(unavailable(
                    "the standing unlock did not relock for the desktop viewer",
                ));
            }
            if !self.surface.relocking() {
                log::info!(
                    "Desktop session: the console relocked in {} ms; showing the lock screen",
                    started.elapsed().as_millis()
                );
                return Ok(());
            }
            sleep(Duration::from_millis(100)).await;
        }
    }

    async fn stream(&self, session: &mut Session) -> Result<(), Error> {
        let hello = timeout(Duration::from_secs(5), session.recv_control())
            .await
            .map_err(|_| unavailable("viewer handshake timed out"))??;
        let native = hello
            .as_deref()
            .and_then(muster_proto::v1::DesktopStreamSettings::from_hello);
        let video = hello
            .as_deref()
            .and_then(muster_proto::v1::DesktopStreamSettings::from_video_hello);
        #[cfg(windows)]
        if native.is_some() {
            return Err(unavailable("this host requires Moonlight"));
        }
        let fixed_keyboard = hello.as_deref() == Some(FIXED_KEYBOARD_HELLO);
        if video.is_none() && native.is_none() && !fixed_keyboard && hello.as_deref() != Some(HELLO)
        {
            return Err(unavailable("unsupported desktop viewer"));
        }
        let daemon = self
            .daemon
            .upgrade()
            .ok_or_else(|| unavailable("daemon stopped"))?;
        let reserve = |expected: Option<&super::occupancy::Occupant>| {
            daemon
                .desktop_occupancy
                .reserve(self.peer, &self.stop, expected)
        };
        let _reservation = match reserve(None) {
            Ok(lease) => lease,
            Err(Some(current)) => {
                let mut busy = Vec::from(*BUSY);
                busy.extend_from_slice(&current.peer.0);
                session.send_control(&busy).await?;
                let choice = timeout(Duration::from_secs(90), session.recv_control())
                    .await
                    .map_err(|_| unavailable("desktop confirmation expired"))??;
                if choice.as_deref() != Some(REPLACE) || !self.console_ready() {
                    return Err(unavailable("desktop takeover cancelled"));
                }
                match reserve(Some(&current)) {
                    Ok(lease) => lease,
                    Err(_) => {
                        session.send_control(CHANGED).await?;
                        let _ = timeout(Duration::from_secs(1), session.recv_control()).await;
                        return Err(unavailable("desktop viewer changed"));
                    }
                }
            }
            Err(None) => return Err(unavailable("desktop viewer changed")),
        };
        // The previous broker must drop its sockets, and its engine must have
        // exited or parked, before the next engine binds.
        let slot = timeout(
            Duration::from_secs(10),
            daemon.desktop_slot.clone().acquire_owned(),
        )
        .await
        .map_err(|_| unavailable("previous desktop viewer is still closing"))?
        .map_err(|_| unavailable("desktop service stopped"))?;
        #[cfg(target_os = "macos")]
        self.relocked().await?;
        #[cfg(target_os = "macos")]
        if let Some(settings) = native {
            if self.surface.initially_locked {
                session.send_control(CAPTURE_UNAVAILABLE).await?;
                return Err(unavailable("locked capture requires Moonlight"));
            }
            return super::native::host(session, settings).await;
        }
        #[cfg(target_os = "macos")]
        let ports = EnginePorts::MUSTER;
        let mouse = session.with_mouse(|| ()).is_ok();
        let viewer_keyboard = fixed_keyboard
            || (video.is_some()
                && hello
                    .as_deref()
                    .is_some_and(muster_proto::v1::DesktopStreamSettings::viewer_has_keyboard));
        // Control includes the keyboard on the lock screen too (ADR 0016):
        // macOS authenticates what is typed there; the engine sends keys only
        // to the locked console's login surface or the unlocked desktop.
        let launch = Launch {
            mouse,
            keyboard: self.lease.keyboard && viewer_keyboard && mouse,
            key: rand::random(),
        };
        // Which input the session carries, and which condition withheld the
        // keyboard. No key content is ever logged.
        log::info!(
            "Desktop session input: mouse={} keyboard={} (control grant={}, viewer offers keyboard={}, opened locked={})",
            launch.mouse,
            launch.keyboard,
            self.lease.keyboard,
            viewer_keyboard,
            self.surface.initially_locked
        );
        if !self.console_ready() {
            return Err(unavailable("desktop permission ended"));
        }
        #[cfg(target_os = "macos")]
        let start_locked = self.surface.initially_locked && !self.surface.unlocked.is_cancelled();
        #[cfg(target_os = "macos")]
        let mut reached = ("display.wake", None);
        #[cfg(target_os = "macos")]
        let started = async {
            wake_display().await?;
            let size = video_mode(video.as_ref(), muster_platform::desktop_pixels())?;
            let mode = format!("{}x{}x{}", size.0, size.1, video.map_or(30, |p| p.fps));
            let parked = match daemon.desktop_idle.take().await {
                // A parked engine serves only the unlocked desktop. Retire it
                // fully before a fresh one binds the same ports.
                Some(parked) if self.surface.initially_locked => {
                    parked.engine.stop().await;
                    None
                }
                parked => parked,
            };
            let process = start(
                &program(CAPTURE_HOST)?,
                parked,
                ports,
                &launch,
                &mode,
                start_locked,
                video.is_none_or(|s| s.show_cursor),
                |stage, status| reached = (stage, status),
            )
            .await?;
            Ok::<_, Error>((process, size))
        }
        .await;
        #[cfg(windows)]
        let started = super::console_worker::request(&launch, video.as_ref()).await;
        let (process, (width, height)) = match started {
            Ok(result) => result,
            Err(error) => {
                // The viewer may stop its stream as soon as it reads the
                // reply, which drops this future: name the reason first.
                #[cfg(target_os = "macos")]
                {
                    let displays = muster_platform::macos::remote_display::displays();
                    log::warn!(
                        "Desktop session capture did not start: {error} (last stage {}{}; displays active {} of {}; locked surface={start_locked})",
                        reached.0,
                        reached.1.map(|code| format!(" {code}")).unwrap_or_default(),
                        displays.active,
                        displays.online,
                    );
                }
                #[cfg(windows)]
                log::warn!("Desktop session capture did not start: {error}");
                #[cfg(windows)]
                let reason = if matches!(&error, Error::Unavailable(s) if s == CONSOLE_MESSAGE) {
                    CONSOLE_UNAVAILABLE
                } else {
                    CAPTURE_UNAVAILABLE
                };
                #[cfg(target_os = "macos")]
                let reason = CAPTURE_UNAVAILABLE;
                session.send_control(reason).await?;
                let _ = timeout(Duration::from_secs(1), session.recv_control()).await;
                return Err(error);
            }
        };
        let ports = process.ports;
        let engine = process.engine.clone();
        #[cfg(windows)]
        let mut connection = {
            if *self.console_session.get_or_init(|| process.session) != process.session
                || !self.console_ready()
            {
                return Err(unavailable(
                    "physical console changed before stream startup",
                ));
            }
            process
        };
        #[cfg(target_os = "macos")]
        let mut active = ActiveHost {
            host: self,
            process: Some(process),
            slot: Some(slot),
        };
        #[cfg(windows)]
        let _slot = slot;
        #[cfg(windows)]
        let launch = launch.for_surface(connection.view_only);
        let mut reply = launch.encode().to_vec();
        if video.is_some() {
            reply[3] = b'2';
            reply.extend(width.to_be_bytes());
            reply.extend(height.to_be_bytes());
        }
        session.send_control(&reply).await?;
        let switch_surface = async {
            #[cfg(target_os = "macos")]
            if start_locked {
                self.surface.unlocked.cancelled().await;
                if !self.console_ready() {
                    return Err(unavailable("desktop permission ended"));
                }
                active
                    .process
                    .as_mut()
                    .ok_or_else(|| unavailable("desktop host ended"))?
                    .owner
                    .write_all(b"U")
                    .await
                    .map_err(|_| unavailable("capture surface switch failed"))?;
            }
            #[cfg(windows)]
            {
                connection.closed().await
            }
            #[cfg(target_os = "macos")]
            std::future::pending::<Result<(), Error>>().await
        };
        tokio::select! {
            biased;
            result=switch_surface=>result,
            error=engine.exited()=>Err(error),
            result=gamestream::host(session,ports,engine.clone())=>Ok(result?),
        }
    }
}
pub(crate) fn admit(
    daemon: &Arc<Daemon>,
    peer: DeviceId,
) -> Option<muster_net::remote_desktop::Sharing> {
    let (mode, lease) = daemon.desktop_permissions.admit(daemon, peer)?;
    #[cfg(target_os = "macos")]
    let surface = {
        let console = console(daemon);
        let Some(surface) = ConsoleSurface::admit(console) else {
            log::info!("Desktop viewer not admitted: the console is covered or not on screen");
            return None;
        };
        // The viewer sees the real lock screen, never the desktop unlocked
        // under the cover: the standing unlock ends first (ADR 0016).
        if console == Console::Standing {
            let asked = daemon.locked_use.end_standing("a Remote viewer");
            log::info!(
                "Desktop viewer admitted onto the standing unlock; ending it (asked={asked})"
            );
        }
        surface
    };
    #[cfg(windows)]
    let surface = {
        if daemon.covered() {
            return None;
        }
        ConsoleSurface::new(false)
    };
    let host = Arc::new(Host {
        surface,
        _admitted: daemon.desktop_occupancy.admit(),
        #[cfg(windows)]
        console_session: Default::default(),
        daemon: Arc::downgrade(daemon),
        lease,
        peer,
        stop: Default::default(),
    });
    let access = if mode == muster_proto::v1::DesktopAccess::Mouse {
        Access::ViewAndMouse
    } else {
        Access::View
    };
    Some(muster_net::remote_desktop::Sharing::new(peer, access, host))
}

/// Local diagnostics exercise the installed capture helper without opening a peer session.
#[cfg(target_os = "macos")]
pub(crate) async fn display_sample(daemon: &Daemon) -> Result<String, Error> {
    if daemon.covered() {
        return Err(unavailable("display is covered"));
    }
    let _slot = daemon
        .desktop_slot
        .try_acquire()
        .map_err(|_| unavailable("desktop in use"))?;
    let mut command = Command::new(program(CAPTURE_HOST)?);
    command
        .arg("--muster-display-sample")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let result = timeout(Duration::from_secs(12), command.output())
        .await
        .map_err(|_| unavailable("display sampler timed out"))?
        .map_err(|_| unavailable("display sampler could not start"))?;
    if !result.status.success() {
        return Err(unavailable("display sampler failed"));
    }
    Ok(String::from_utf8_lossy(&result.stdout).trim().to_owned())
}

pub(super) fn video_mode(
    video: Option<&muster_proto::v1::DesktopStreamSettings>,
    display: Option<(u32, u32)>,
) -> Result<(u16, u16), Error> {
    match video {
        None => Ok((1280, 720)),
        Some(settings) => display
            .and_then(|(w, h)| settings.video_size(w, h))
            .ok_or_else(|| unavailable("cannot read a valid primary display size")),
    }
}

// Like the crate's other platform entry points: the lock parameter differs
// by platform, which an options struct would only move into `cfg` fields.
#[allow(clippy::too_many_arguments)]
pub(super) async fn start(
    executable: &Path,
    parked: Option<HostProcess>,
    ports: EnginePorts,
    launch: &Launch,
    mode: &str,
    #[cfg(not(windows))] _locked: bool,
    #[cfg(windows)] lock_window: Option<(u32, usize)>,
    cursor: bool,
    mut stage: impl FnMut(&'static str, Option<u16>) + Send,
) -> Result<HostProcess, Error> {
    stage("engine.directory", None);
    let (directory, warm) = if let Some(host) = parked.filter(|host| host.engine.pid().is_some()) {
        (host.directory, Some((host.engine, host.owner, host.status)))
    } else {
        (
            {
                let mut builder = tempfile::Builder::new();
                builder.prefix("muster-desktop-");
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    builder.permissions(std::fs::Permissions::from_mode(0o700));
                }
                builder.tempdir()
            }
            .map_err(|_| unavailable("cannot create a private engine directory"))?,
            None,
        )
    };
    let dir = directory.path();
    #[cfg(windows)]
    let private = dir.join("session");
    #[cfg(windows)]
    let dir = {
        muster_local::create_private_directory(&private)
            .map_err(|_| unavailable("cannot protect host credentials"))?;
        private.as_path()
    };
    stage("engine.tls", None);
    let tls_error = || unavailable("cannot set up private desktop engine TLS");
    let server =
        rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).map_err(|_| tls_error())?;
    let client = rcgen::generate_simple_self_signed(vec!["muster-viewer.invalid".into()])
        .map_err(|_| tls_error())?;
    let cert = server.cert.pem();
    let client_cert = client.cert.pem().replace("\r\n", "\n");
    let mut roots = rustls::RootCertStore::empty();
    roots
        .add(server.cert.der().clone())
        .map_err(|_| tls_error())?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|_| tls_error())?
        .with_root_certificates(roots)
        .with_client_auth_cert(
            vec![client.cert.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(client.key_pair.serialize_der()).into(),
        )
        .map_err(|_| tls_error())?;
    // The host verifies the selected client on each HTTPS connection.
    config.resumption = rustls::client::Resumption::disabled();
    let client = reqwest::Client::builder()
        .use_preconfigured_tls(config)
        .http1_only()
        // Sunshine closes the applist connection after writing the response.
        .pool_max_idle_per_host(0)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(1))
        .timeout(Duration::from_secs(12))
        .build()
        .map_err(|_| tls_error())?;
    #[cfg(windows)]
    stage("engine.reserve_ports", None);
    #[cfg(windows)]
    let (ports, reservations) = ports.reserve_host_tcp()?;
    let base = ports.base();
    let media_base = ports.media_base();
    stage("engine.configuration", None);
    let config_directory = dir.display();
    let config = format!(
        "port = {base}\nmuster_media_port = {media_base}\npkey = {config_directory}/host.key\ncert = {config_directory}/host.pem\nfile_apps = {config_directory}/apps.json\n"
    );
    for (name, bytes) in [
        ("sunshine.conf", config.as_bytes()),
        ("host.pem", cert.as_bytes()),
        ("host.key", server.key_pair.serialize_pem().as_bytes()),
        ("apps.json", br#"{"env":{},"apps":[]}"#),
    ] {
        std::fs::write(dir.join(name), bytes)
            .map_err(|_| unavailable("cannot prepare private host configuration"))?;
    }
    stage("engine.spawn", None);
    let (engine, mut owner, status) = if let Some((engine, mut owner, status)) = warm {
        owner
            .write_all(b"R")
            .await
            .map_err(|_| unavailable("cannot resume idle host"))?;
        (engine, owner, status)
    } else {
        let mut cmd = Command::new(executable);
        #[cfg(target_os = "macos")]
        {
            cmd.current_dir(dir)
                .env_remove("MUSTER_DESKTOP_LOCK_SURFACE");
            if _locked {
                cmd.env("MUSTER_DESKTOP_LOCK_SURFACE", "1");
            }
        }
        #[cfg(windows)]
        cmd.current_dir(
            executable
                .parent()
                .ok_or_else(|| unavailable("missing host directory"))?,
        );
        #[cfg(windows)]
        if let Some((pid, hwnd)) = lock_window {
            cmd.arg("--muster-lock-window")
                .arg(pid.to_string())
                .arg(hwnd.to_string());
        } else {
            cmd.arg("--muster-managed");
        }
        #[cfg(not(windows))]
        cmd.arg("--muster-managed");
        cmd.arg(dir.join("sunshine.conf"))
            .env("MUSTER_DESKTOP_SESSION_DIR", dir)
            .stdout(Stdio::piped());
        #[cfg(windows)]
        drop(reservations);
        let (child, owner, status) = Engine::launch(&mut cmd)?;
        (
            Arc::new(child),
            owner,
            status.ok_or_else(|| unavailable("missing host status pipe"))?,
        )
    };
    // A failed launch stops the engine it spawned and waits for its exit,
    // so the next attempt never races it for the fixed ports (ADR 0016).
    let retire = engine.clone();
    let launched: Result<HostProcess, Error> = async move {
    #[cfg(windows)]
    stage("engine.job", None);
    #[cfg(windows)]
    let job = engine
        .capture_job()
        .map_err(|_| unavailable("cannot contain the capture process tree"))?;
    stage("engine.bootstrap", None);
    let mut bootstrap = Vec::from(*b"MST1");
    if !cursor {
        bootstrap[3] = b'2';
    }
    bootstrap.push(launch.input_mode());
    bootstrap.extend(
        u16::try_from(client_cert.len())
            .map_err(|_| tls_error())?
            .to_be_bytes(),
    );
    bootstrap.extend(client_cert.as_bytes());
    owner
        .write_all(&bootstrap)
        .await
        .map_err(|_| unavailable("host rejected bootstrap"))?;
    let origin = format!("https://127.0.0.1:{}", base - 5);
    stage("applist.connect", None);
    let ready = async {
        loop {
            if let Ok(response) = client.get(format!("{origin}/applist")).send().await {
                stage("applist.response", Some(response.status().as_u16()));
                let xml = bounded_xml(response).await?;
                stage("applist.pairing", None);
                if !xml.contains("status_code=\"200\"")
                    || !xml.contains("<AppTitle>Desktop</AppTitle>")
                    || !xml.contains("<ID>0</ID>")
                {
                    return Err(unavailable(
                        "packaged host rejected private desktop pairing",
                    ));
                }
                return Ok(());
            }
            sleep(Duration::from_millis(150)).await;
        }
    };
    tokio::select! {
        error=engine.exited()=>{
            stage("applist.engine_exited", None);
            return Err(error);
        },
        result=timeout(Duration::from_secs(30),ready)=>result.map_err(|_|unavailable("desktop host did not start in time"))??,
    }
    stage("launch.request", None);
    let key = hex::encode(&launch.key[..16]);
    let iv = i32::from_be_bytes(launch.key[16..].try_into().unwrap());
    let response = client
        .get(format!("{origin}/launch"))
        .query(&[
            ("appid", "0"),
            ("mode", mode),
            ("sops", "0"),
            ("rikey", &key),
            ("rikeyid", &iv.to_string()),
            ("localAudioPlayMode", "0"),
            ("surroundAudioInfo", "196610"),
            ("corever", "1"),
            ("additionalStates", "1"),
        ])
        .send()
        .await
        .map_err(|err| {
            let label = if err.is_timeout() {
                "launch.timeout"
            } else if err.is_connect() {
                "launch.connect"
            } else {
                "launch.send"
            };
            stage(label, None);
            unavailable("private desktop launch connection failed")
        })?;
    stage("launch.response", Some(response.status().as_u16()));
    let xml = bounded_xml(response).await?;
    stage("launch.status", None);
    if xml.contains("status_code=\"503\"") {
        stage("launch.capture_encoder", Some(503));
        return Err(unavailable(
            "host capture/encoder unavailable (503); check the interactive display and screen capture permissions",
        ));
    }
    let invalid_launch = || unavailable("host did not return an encrypted desktop session");
    if !xml.contains("status_code=\"200\"") {
        return Err(invalid_launch());
    }
    stage("launch.gamesession", Some(200));
    if !xml.contains("<gamesession>1</gamesession>") {
        return Err(invalid_launch());
    }
    stage("launch.rtsp_endpoint", Some(200));
    if !xml.contains(&format!(
        "<sessionUrl0>rtspenc://127.0.0.1:{}</sessionUrl0>",
        base + 21
    )) {
        return Err(invalid_launch());
    }
    Ok(HostProcess {
        #[cfg(windows)]
        _job: job,
        ports,
        directory,
        engine,
        owner,
        status,
    })
    }
    .await;
    if launched.is_err() {
        retire.stop().await;
    }
    launched
}

async fn bounded_xml(mut response: reqwest::Response) -> Result<String, Error> {
    let invalid = || unavailable("invalid private host response");
    if !response.status().is_success() {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| invalid())? {
        if chunk.len() > 65536 - bytes.len() {
            return Err(invalid());
        }
        bytes.extend(chunk);
    }
    String::from_utf8(bytes).map_err(|_| invalid())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(target_os = "macos")]
    const LOCKED: Console = Console::Session { locked: true };
    #[cfg(target_os = "macos")]
    const UNLOCKED: Console = Console::Session { locked: false };

    #[cfg(target_os = "macos")]
    #[test]
    fn remote_surface_allows_one_unlock_of_the_admitted_console() {
        let surface = ConsoleSurface::admit(LOCKED).unwrap();
        assert!(!surface.relocking());
        assert!(surface.accepts(LOCKED));
        assert!(!surface.unlocked.is_cancelled());
        assert!(surface.accepts(UNLOCKED));
        assert!(surface.unlocked.is_cancelled());
        assert!(surface.accepts(UNLOCKED));
        assert!(!surface.accepts(LOCKED));
        assert!(!surface.accepts(Console::Covered));
        let desktop = ConsoleSurface::admit(UNLOCKED).unwrap();
        assert!(desktop.accepts(UNLOCKED));
        assert!(!desktop.accepts(LOCKED));
        assert!(!desktop.accepts(Console::Covered));
        assert!(ConsoleSurface::admit(Console::Covered).is_none());
    }

    /// ADR 0016: the desktop unlocked under the Locked Use cover is never
    /// streamed. A viewer admitted onto the standing unlock waits for its
    /// relock and then shows the lock screen; any other Locked Use, or the
    /// standing unlock coming back, ends the session.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_viewer_admitted_onto_the_standing_unlock_starts_on_the_relocked_console() {
        let surface = ConsoleSurface::admit(Console::Standing).unwrap();
        assert!(surface.initially_locked);
        assert!(surface.relocking());
        assert!(surface.accepts(Console::Standing));
        // The relock is seen: the lock screen, as for a locked admission.
        assert!(surface.accepts(LOCKED));
        assert!(!surface.relocking());
        assert!(!surface.unlocked.is_cancelled());
        // The standing unlock or another cover after the relock ends it.
        assert!(!surface.accepts(Console::Standing));
        assert!(!surface.accepts(Console::Covered));
        // The viewer's own unlock of the real lock screen is followed once.
        assert!(surface.accepts(UNLOCKED));
        assert!(surface.unlocked.is_cancelled());
        assert!(!surface.accepts(LOCKED));

        // A console seen unlocked before any relock was not relocked for
        // this viewer.
        let unrelocked = ConsoleSurface::admit(Console::Standing).unwrap();
        assert!(!unrelocked.accepts(UNLOCKED));
        assert!(!unrelocked.unlocked.is_cancelled());

        // The wait for the relock is bounded.
        let late = ConsoleSurface {
            relock_until: Some(tokio::time::Instant::now()),
            ..ConsoleSurface::admit(Console::Standing).unwrap()
        };
        assert!(!late.accepts(Console::Standing));
    }

    /// An unlocked desktop session follows no cover: the Locked Use cover
    /// rising over it, standing or not, ends the session (ADR 0016).
    #[cfg(target_os = "macos")]
    #[test]
    fn a_desktop_session_never_follows_the_console_under_a_cover() {
        let desktop = ConsoleSurface::admit(UNLOCKED).unwrap();
        assert!(!desktop.relocking());
        assert!(!desktop.accepts(Console::Standing));
        assert!(!desktop.accepts(Console::Covered));
        let lock_screen = ConsoleSurface::admit(LOCKED).unwrap();
        assert!(!lock_screen.accepts(Console::Standing));
    }

    #[test]
    fn configured_viewers_require_the_worker_display_extent() {
        let settings = muster_proto::v1::DesktopStreamSettings {
            long_edge: 1920,
            ..muster_proto::v1::DesktopStreamSettings::ORIGINAL
        };
        assert!(video_mode(Some(&settings), None).is_err());
        assert!(video_mode(Some(&settings), Some((0, 1080))).is_err());
        assert_eq!(
            video_mode(Some(&settings), Some((1440, 2560))).unwrap(),
            (1080, 1920)
        );
        assert_eq!(video_mode(None, None).unwrap(), (1280, 720));
    }

    /// Run on an opted-in test host with the packaged Muster capture tool.
    #[tokio::test]
    #[ignore = "requires an interactive Mac and a locally selected Sunshine test binary"]
    async fn private_host_launch() {
        let executable = std::env::var_os("MUSTER_TEST_SUNSHINE").expect("test host executable");
        let launch = Launch {
            mouse: false,
            keyboard: false,
            key: rand::random(),
        };
        let result = start(
            Path::new(&executable),
            None,
            EnginePorts::MUSTER,
            &launch,
            "1280x720x30",
            #[cfg(not(windows))]
            false,
            #[cfg(windows)]
            None,
            true,
            |_, _| {},
        )
        .await;
        match result {
            Ok(_process) => eprintln!("Private host accepted encrypted view-only launch"),
            Err(error) => panic!("{error}"),
        }
    }
}
