use super::*;
use muster_agent::cli::runtime::catboss;
use muster_agent::native_runtime::{self, Destination};
use std::{collections::HashMap, net::Ipv4Addr, sync::Arc};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

/// Where a new task for `provider` goes under its stored route (ADR 0014).
/// `None` is a stored route this daemon cannot read: no new task. A program
/// inside `roots`, which the container can write, is never selected.
fn destination(
    provider: &str,
    route: Option<&native_runtime::Route>,
    roots: &[PathBuf],
) -> Result<Destination, Error> {
    let Some(route) = route else {
        return Ok(Destination::Unavailable);
    };
    routes::resolve(route, &routes::inventory(provider), roots)
}

/// A pinned CatBoss destination. The record is JSON so that daemons before
/// archived ADR 0374, which know only `desktop` and `cli:<path>`, refuse it as
/// unreadable instead of resuming the task with personal credentials.
#[derive(Serialize, Deserialize)]
struct GatewayPin {
    route: String,
    program: PathBuf,
    model: String,
}

/// The pin record for a destination; `None` for one that is never pinned.
fn pin_record(destination: &Destination) -> Option<String> {
    Some(match destination {
        Destination::Desktop => "desktop".into(),
        Destination::Cli(p) => format!("cli:{}", p.display()),
        Destination::Gateway { program, model } => serde_json::to_string(&GatewayPin {
            route: "catboss".into(),
            program: program.clone(),
            model: model.clone(),
        })
        .ok()?,
        Destination::Unavailable => return None,
    })
}

/// The destination a pinned task resumes on. The route stored now plays no
/// part: a pinned task is never re-routed. A desktop pin needs its app
/// installed, whichever route new tasks take. A program pin needs a native
/// executable outside `roots`, the directories the container can write.
fn read_pin(
    saved: &str,
    roots: &[PathBuf],
    desktop: impl FnOnce() -> Option<bool>,
) -> Result<Destination, Error> {
    let unavailable = || {
        Error::Unavailable(muster_agent::display!(
            daemon_errors::TASK_ORIGINAL_CLI_UNAVAILABLE
        ))
    };
    if saved == "desktop" {
        return match desktop() {
            Some(true) => Ok(Destination::Desktop),
            Some(false) => Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::TASK_REQUIRES_ORIGINAL_DESKTOP_APPLICATION
            ))),
            None => Err(Error::Unavailable(muster_agent::display!(
                daemon_errors::DESKTOP_APPLICATION_INVENTORY_UNAVAILABLE
            ))),
        };
    }
    if let Some(p) = saved.strip_prefix("cli:") {
        let p = PathBuf::from(p);
        if !routes::pinnable(&p, roots) {
            return Err(unavailable());
        }
        return Ok(Destination::Cli(p));
    }
    if saved.starts_with('{')
        && let Ok(pin) = serde_json::from_str::<GatewayPin>(saved)
        && pin.route == "catboss"
    {
        catboss::model_id(&pin.model).map_err(|_| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::TASK_DESTINATION_UNREADABLE
            ))
        })?;
        if !routes::pinnable(&pin.program, roots) {
            return Err(unavailable());
        }
        return Ok(Destination::Gateway {
            program: pin.program,
            model: pin.model,
        });
    }
    Err(Error::Invalid(muster_agent::display!(
        daemon_errors::TASK_DESTINATION_UNREADABLE
    )))
}

/// A record written where daemons before the host-only pin store kept it,
/// inside the data root the container mounts: the container may have written
/// it. A desktop record is taken as is. A program record must also pass the
/// pinned-program rule and name a program this host would run for the
/// provider now (`known`); any other one refuses the task. A planted
/// `cli:/bin/sh` would otherwise run a script the task wrote.
fn legacy_pin(
    saved: &str,
    roots: &[PathBuf],
    known: impl FnOnce() -> Vec<PathBuf>,
    desktop: impl FnOnce() -> Option<bool>,
) -> Result<Destination, Error> {
    let destination = read_pin(saved, roots, desktop)?;
    let program = match &destination {
        Destination::Cli(program) | Destination::Gateway { program, .. } => program,
        Destination::Desktop | Destination::Unavailable => return Ok(destination),
    };
    let same = |known: &Path| {
        known == program
            || matches!((known.canonicalize(), program.canonicalize()), (Ok(a), Ok(b)) if a == b)
    };
    if known().iter().any(|known| same(known)) {
        Ok(destination)
    } else {
        Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::TASK_EARLIER_RUNTIME_RECORD_CANNOT_VERIFIED
        )))
    }
}

/// Where one task's pin is kept: the host-only store beside the daemon's
/// Multica configuration, and the record daemons before it wrote inside the
/// data root the container mounts.
struct PinPaths {
    private: PathBuf,
    legacy: PathBuf,
}

impl PinPaths {
    fn new(
        config: &Path,
        session_root: &Path,
        key: &str,
        roots: &[PathBuf],
    ) -> Result<Self, Error> {
        Ok(Self {
            private: host_state::private_dir(config, "multica-pins", roots)?.join(key),
            legacy: session_root.join("destination"),
        })
    }
}

// Pin a task's destination before opening a provider process. A resumed
// desktop task cannot become a fresh CLI task when its app disappears, and a
// changed route applies only to tasks that have not been pinned yet.
// The route is read from `config` only for a task that has no pin yet; an
// unreadable configuration then takes no task.
fn pinned_destination(
    paths: &PinPaths,
    provider: &str,
    config: &Path,
    roots: &[PathBuf],
) -> Result<Destination, Error> {
    let select = &|| {
        destination(
            provider,
            read_config(config)?.route(provider).as_ref(),
            roots,
        )
    };
    // A pin from before the host-only store names the CLI this host resolves
    // for the provider (all those daemons pinned) or what the route selects.
    let known = || {
        let mut known: Vec<PathBuf> = routes::inventory(provider).cli.into_iter().collect();
        if let Ok(Destination::Cli(program) | Destination::Gateway { program, .. }) = select() {
            known.push(program);
        }
        known
    };
    pin(paths, roots, select, known, || {
        routes::desktop_installed(provider)
    })
}

/// Read one task's pin, migrate a verified legacy one, or pin what `select`
/// chooses. Once the host-only record exists, the legacy location is never
/// read again.
fn pin(
    paths: &PinPaths,
    roots: &[PathBuf],
    select: impl Fn() -> Result<Destination, Error>,
    known: impl Fn() -> Vec<PathBuf>,
    desktop: impl Fn() -> Option<bool>,
) -> Result<Destination, Error> {
    if let Some(saved) = read_record(&paths.private)? {
        return read_pin(&saved, roots, &desktop);
    }
    let selected = match read_record(&paths.legacy)? {
        Some(saved) => legacy_pin(&saved, roots, &known, &desktop)?,
        None => select()?,
    };
    let Some(record) = pin_record(&selected) else {
        return Ok(selected);
    };
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    // `create_new` also refuses a link planted at the path.
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    match options.open(&paths.private) {
        Ok(mut f) => {
            f.write_all(record.as_bytes()).map_err(io)?;
            f.sync_all().map_err(io)?;
            Ok(selected)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            pin(paths, roots, select, known, desktop)
        }
        Err(e) => Err(io(e)),
    }
}

/// One bounded pin record; `None` when there is none. A link, a directory, a
/// FIFO or an oversized file is refused, never followed or waited on.
fn read_record(path: &Path) -> Result<Option<String>, Error> {
    use std::io::Read;
    let unreadable = || {
        Error::Invalid(muster_agent::display!(
            daemon_errors::TASK_DESTINATION_UNREADABLE
        ))
    };
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(unreadable()),
    };
    if !file.metadata().map_err(|_| unreadable())?.is_file() {
        return Err(unreadable());
    }
    let mut saved = String::new();
    file.take(16 * 1024 + 1)
        .read_to_string(&mut saved)
        .map_err(|_| unreadable())?;
    if saved.len() > 16 * 1024 {
        return Err(unreadable());
    }
    Ok(Some(saved))
}
async fn line<R: tokio::io::AsyncBufRead + Unpin>(r: &mut R) -> Option<String> {
    let mut s = String::new();
    let n = r.take(65537).read_line(&mut s).await.ok()?;
    if n == 0 || n > 65536 || !s.ends_with('\n') {
        return None;
    }
    Some(s.trim_end_matches(['\n', '\r']).into())
}
fn decode(s: &str) -> Option<String> {
    use base64::Engine;
    String::from_utf8(base64::engine::general_purpose::STANDARD.decode(s).ok()?).ok()
}
struct Launch {
    provider: String,
    cwd: PathBuf,
    args: Vec<String>,
    env: HashMap<String, String>,
}

/// The launch shapes `muster_acp::scheduler::codex` answers `initialize` for.
///
/// Keep this list identical to that adapter's `launch_supported`: a wider gate
/// would hand the adapter a launch it refuses, and a narrower one would refuse
/// a launch the adapter serves (for example a scheduler that starts the
/// wrapper with no arguments at all).
fn codex_launch_supported(args: &[String]) -> bool {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    matches!(
        args.as_slice(),
        [] | ["app-server"] | ["app-server", "--listen", "stdio://"]
    )
}

/// Claude Code emits the newline-delimited JSON the adapter reads only when it
/// runs with stream-json input. A launch without it can never speak this
/// protocol, so the bridge refuses it instead of forwarding a dead stream.
fn claude_stream_json(args: &[String]) -> bool {
    args.iter()
        .any(|a| a == "--input-format" || a == "--input-format=stream-json")
}

async fn handshake<R: tokio::io::AsyncBufRead + Unpin>(
    r: &mut R,
    token: &str,
    root: &Path,
) -> Option<Launch> {
    if line(r).await? != token || line(r).await? != "MUSTER_NATIVE_V1" {
        return None;
    }
    let provider = line(r).await?;
    if !matches!(provider.as_str(), "codex" | "claude") {
        return None;
    }
    let cwd = PathBuf::from(decode(&line(r).await?)?);
    let cwd = cwd.canonicalize().ok()?;
    let root = root.canonicalize().ok()?;
    if !cwd.is_dir() || !cwd.starts_with(&root) {
        return None;
    }
    let count = line(r).await?.parse::<usize>().ok()?;
    if count > 128 {
        return None;
    }
    let mut args = Vec::new();
    for _ in 0..count {
        args.push(decode(&line(r).await?)?)
    }
    if provider == "codex" && !codex_launch_supported(&args) {
        return None;
    }
    if provider == "claude" && !claude_stream_json(&args) {
        return None;
    }
    let mut env = HashMap::new();
    for _ in 0..128 {
        let s = line(r).await?;
        if s.is_empty() {
            return Some(Launch {
                provider,
                cwd,
                args,
                env,
            });
        }
        let (k, v) = s.split_once('=')?;
        if !k.starts_with("MULTICA_")
            || !k
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
        {
            return None;
        }
        env.insert(k.into(), v.into());
    }
    None
}

/// One task's session root, keyed by provider, directory and task identity.
///
/// The task identity is required. Without it two scheduler tasks that share a
/// directory would land on the same binding and a resume could continue the
/// wrong conversation, so the connection is refused before any session state
/// is created.
fn session_key(provider: &str, cwd: &Path, task_id: Option<&str>) -> Result<String, Error> {
    let task = task_id
        .map(str::trim)
        .filter(|task| !task.is_empty())
        .ok_or_else(|| {
            Error::Unavailable(muster_agent::display!(daemon_errors::TASK_IDENTITY_MISSING))
        })?;
    use sha2::{Digest, Sha256};
    Ok(hex::encode(Sha256::digest(format!(
        "{}\0{}\0{}",
        provider,
        cwd.display(),
        task
    ))))
}

/// The host data root and the same root as the container sees it.
fn bridge_roots(c: &Config) -> (PathBuf, PathBuf) {
    let root = Path::new(&c.data_dir).to_path_buf();
    let shared = if c.managed {
        PathBuf::from("/muster")
    } else {
        root.clone()
    };
    (root, shared)
}

/// Production accepts only the container bridge's private address. Test builds
/// additionally accept loopback so the listener can be exercised on an
/// ordinary host; shipped builds compile `cfg!(test)` to false and keep the
/// strict rule.
fn gateway_address(gateway: &str) -> Result<Ipv4Addr, Error> {
    let address: Ipv4Addr = gateway.parse().map_err(|_| {
        Error::Invalid(muster_agent::display!(
            daemon_errors::INVALID_CONTAINER_GATEWAY
        ))
    })?;
    if !address.is_private() && !(cfg!(test) && address.is_loopback()) {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::CONTAINER_GATEWAY_MUST_PRIVATE
        )));
    }
    Ok(address)
}

fn bridge_token() -> Result<String, Error> {
    let mut random = [0u8; 32];
    std::io::Read::read_exact(
        &mut std::fs::File::open("/dev/urandom").map_err(io)?,
        &mut random,
    )
    .map_err(io)?;
    Ok(hex::encode(random))
}

/// Bind the private bridge listener and mint this bridge process's token.
async fn bind_bridge(gateway: &str) -> Result<(tokio::net::TcpListener, u16, String), Error> {
    let listener = tokio::net::TcpListener::bind((gateway_address(gateway)?, 0))
        .await
        .map_err(io)?;
    let port = listener.local_addr().map_err(io)?.port();
    Ok((listener, port, bridge_token()?))
}

/// Write the token, the framing command and the provider wrappers the container
/// executes. The wrappers carry no credential; they read the token file at
/// launch, and the runtime command authenticates the connection with it.
fn write_bridge_files(c: &Config, gateway: &str, port: u16, token: &str) -> Result<(), Error> {
    let (root, shared) = bridge_roots(c);
    private_write(&root.join("bridge-token"), token.as_bytes())?;
    private_write(
        &root.join("runtime-command"),
        include_bytes!("../../../../deploy/multica/runtime-command"),
    )?;
    for provider in ["codex", "claude"] {
        let wrapper = format!(
            "#!/bin/sh\n# Muster runtime bridge\nexport MUSTER_RUNTIME_PROVIDER={} MUSTER_BRIDGE_HOST={} MUSTER_BRIDGE_PORT={} MUSTER_BRIDGE_VERSION_FILE={}\nMUSTER_BRIDGE_TOKEN=$(cat {})\nexport MUSTER_BRIDGE_TOKEN\nexec /bin/sh {} \"$@\"\n",
            quote(provider),
            quote(gateway),
            port,
            quote(&shared.join(format!("version-{provider}")).to_string_lossy()),
            quote(&shared.join("bridge-token").to_string_lossy()),
            quote(&shared.join("runtime-command").to_string_lossy())
        );
        private_write(
            &root.join(format!("runtime-{provider}")),
            wrapper.as_bytes(),
        )?;
    }
    Ok(())
}

/// Delete task-scoped launchers left by a previous bridge process. The bridge
/// calls this before it serves; `Manager` also calls it at daemon startup so a
/// crashed bridge leaves no usable credential behind. Launchers that daemons
/// before archived ADR 0379 left in the data root are deleted too; a link there is
/// never followed.
pub(super) fn revoke_stale(config: &Path, c: &Config) -> Result<(), Error> {
    let legacy = Path::new(&c.data_dir).join(".runtime-credentials");
    if std::fs::symlink_metadata(&legacy).is_ok_and(|m| m.is_dir()) {
        muster_acp::TaskCredential::revoke_stale(&legacy)
            .map_err(|e| Error::Unavailable(e.into()))?;
    }
    let store = host_state::credentials(config, &routes::mounted_roots(c))?;
    muster_acp::TaskCredential::revoke_stale(&store).map_err(|e| Error::Unavailable(e.into()))
}

/// Remove the retired kiro-cli compatibility alias, and only when it is ours.
async fn remove_legacy_alias(manager: &Manager, c: &Config) -> Result<(), Error> {
    manager.command(&["exec",&c.container_name,"sh","-c","if [ -f /usr/local/bin/kiro-cli ] && grep -q 'MUSTER_BRIDGE' /usr/local/bin/kiro-cli; then rm /usr/local/bin/kiro-cli; fi"],10).await?;
    Ok(())
}

/// Installs changed wrappers and removes ours for unavailable providers, all
/// in one guest process: Apple's runtime helper keeps about 75 KB for every
/// exec until the container stops (ADR 0014).
const RECONCILE_WRAPPERS: &str = r#"set -eu; while [ $# -gt 0 ]; do case $1 in install) cmp -s "$2" "$3" || install -m 0755 "$2" "$3"; shift 3 ;; remove) if [ -f "$2" ] && grep -q '^# Muster runtime bridge$' "$2"; then rm -- "$2"; fi; shift 2 ;; *) exit 2 ;; esac; done"#;

async fn refresh_wrappers(
    manager: &Manager,
    c: &Config,
    incarnation: &str,
    destinations: &[Destination; 2],
) -> Result<(), Error> {
    let root = Path::new(&c.data_dir);
    let shared = if c.managed {
        PathBuf::from("/muster")
    } else {
        root.to_path_buf()
    };
    let mut steps: Vec<String> = Vec::new();
    for (provider, dest) in ["codex", "claude"].into_iter().zip(destinations) {
        let command = if provider == "claude" {
            "muster-native-claude"
        } else {
            "codex"
        };
        let guest = format!("/usr/local/bin/{command}");
        if *dest == Destination::Unavailable {
            steps.extend(["remove".into(), guest]);
            continue;
        }
        let version = match dest {
            Destination::Desktop => {
                if provider == "codex" {
                    "codex-cli 0.100.0 (Muster protocol compatibility)".to_string()
                } else {
                    "2.0.0 (Claude Code; Muster protocol compatibility)".to_string()
                }
            }
            Destination::Cli(program) | Destination::Gateway { program, .. } => {
                String::from_utf8(run(program, &["--version"], 5).await?).map_err(|_| {
                    Error::Unavailable(muster_agent::display!(
                        daemon_errors::CLI_VERSION_UNREADABLE
                    ))
                })?
            }
            Destination::Unavailable => unreachable!(),
        };
        private_write(
            &root.join(format!("version-{provider}")),
            version.trim().as_bytes(),
        )?;
        steps.extend([
            "install".into(),
            shared
                .join(format!("runtime-{provider}"))
                .to_string_lossy()
                .into_owned(),
            guest,
        ]);
    }
    let steps: Vec<&str> = steps.iter().map(String::as_str).collect();
    if let Some(reconciled) = manager
        .shell(c, incarnation, RECONCILE_WRAPPERS, &steps, 10)
        .await
    {
        return reconciled;
    }
    let mut args = vec![
        "exec",
        &c.container_name,
        "sh",
        "-c",
        RECONCILE_WRAPPERS,
        "reconcile",
    ];
    args.extend(steps);
    manager.command(&args, 10).await?;
    Ok(())
}

#[cfg(unix)]
pub(super) async fn ensure(
    manager: &Manager,
    c: &Config,
    socket: &Path,
    gateway: &str,
    incarnation: &str,
) -> Result<(), Error> {
    // Only the host-only copy is run; one a daemon before archived ADR 0379 left in the
    // data root is never copied from, since the container could have replaced it.
    if !host_state::host_cli(&manager.path, &routes::mounted_roots(c))?.is_file()
        && !provision_local_host_cli(manager, c).await?
    {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::HOST_MULTICA_CLI_MISSING_USE_INSTALL
        )));
    }
    let mut bridge = manager.bridge.lock().await;
    let rebound = listen(&mut bridge, c, &manager.path, socket, gateway).await?;
    let [codex, claude] = routes::PROVIDERS;
    let roots = routes::mounted_roots(c);
    let destinations = [
        destination(codex, c.route(codex).as_ref(), &roots)?,
        destination(claude, c.route(claude).as_ref(), &roots)?,
    ];
    let bridge = bridge.as_mut().expect("listen publishes a bridge");
    reconcile_wrappers(manager, c, incarnation, &destinations, bridge).await?;
    if rebound {
        remove_legacy_alias(manager, c).await?;
    }
    Ok(())
}

/// A bridge listener and the container gateway it is bound to.
pub(super) struct Bridge {
    gateway: String,
    context: (String, String, bool, String),
    wrappers: Option<WrapperRefresh>,
    pub(super) task: tokio::task::JoinHandle<()>,
}

fn bridge_context(c: &Config) -> (String, String, bool, String) {
    (
        c.container_name.clone(),
        c.data_dir.clone(),
        c.managed,
        workspaces(c),
    )
}

// Cache only successful provisioning. Never cache authorization or daemon health.
const WRAPPER_RECHECK: Duration = Duration::from_secs(300);
#[derive(PartialEq, Eq)]
struct WrapperKey {
    container: String,
    incarnation: String,
    data_dir: String,
    managed: bool,
    destinations: [Destination; 2],
}
struct WrapperRefresh {
    key: WrapperKey,
    at: std::time::Instant,
}
async fn reconcile_wrappers(
    manager: &Manager,
    c: &Config,
    incarnation: &str,
    destinations: &[Destination; 2],
    bridge: &mut Bridge,
) -> Result<(), Error> {
    let key = WrapperKey {
        container: c.container_name.clone(),
        incarnation: incarnation.into(),
        data_dir: c.data_dir.clone(),
        managed: c.managed,
        destinations: destinations.clone(),
    };
    // Missing incarnation evidence must not turn a restart into a cache hit.
    if !incarnation.is_empty()
        && bridge
            .wrappers
            .as_ref()
            .is_some_and(|saved| saved.key == key && saved.at.elapsed() < WRAPPER_RECHECK)
    {
        return Ok(());
    }
    bridge.wrappers = None;
    refresh_wrappers(manager, c, incarnation, destinations).await?;
    bridge.wrappers = Some(WrapperRefresh {
        key,
        at: std::time::Instant::now(),
    });
    Ok(())
}

/// Keep a listener on the container's current gateway and publish its port and
/// token. Apple's container network can come back on another subnet; the old
/// address then leaves the host, and its listener stays open but can never be
/// reached again. Returns whether a new listener was published.
#[cfg(unix)]
async fn listen(
    bridge: &mut Option<Bridge>,
    c: &Config,
    config: &Path,
    socket: &Path,
    gateway: &str,
) -> Result<bool, Error> {
    if bridge.as_ref().is_some_and(|b| {
        b.gateway == gateway && b.context == bridge_context(c) && !b.task.is_finished()
    }) {
        return Ok(false);
    }
    let (listener, port, token) = bind_bridge(gateway).await?;
    if let Some(old) = bridge.take() {
        // Its connections came through an address the guest no longer reaches;
        // end them before their launchers are revoked.
        old.task.abort();
        let _ = old.task.await;
    }
    revoke_stale(config, c)?;
    write_bridge_files(c, gateway, port, &token)?;
    let allowed = PathBuf::from(workspaces(c));
    *bridge = Some(Bridge {
        gateway: gateway.to_owned(),
        context: bridge_context(c),
        wrappers: None,
        task: spawn_bridge(
            listener,
            token,
            socket.to_path_buf(),
            Path::new(&c.data_dir).to_path_buf(),
            allowed,
            c.server_url.clone(),
            config.to_path_buf(),
            routes::mounted_roots(c).into(),
        ),
    });
    Ok(true)
}

/// The private CLI profiles of CatBoss-routed tasks, beside the daemon's
/// Multica configuration. They stay out of the data root the container
/// mounts, so a task cannot plant configuration its host CLI would load.
fn gateway_profiles(config: &Path, roots: &[PathBuf]) -> Result<PathBuf, Error> {
    host_state::private_dir(config, "multica-catboss", roots)
}

/// Serve one listener for this process's lifetime. Each connection is one
/// scheduler task: a connection that cannot prove a task identity is dropped
/// before any provider process or session directory is created. Each new
/// task reads the stored route from `config` when it is pinned, and keeps its
/// pin beside `config`, out of the mounted `roots`. The host Multica CLI, task
/// launchers and desktop session bindings come from the host-only store beside
/// `config` too; `root`, which the container writes, is read only for the
/// legacy pins ADR 0014 verifies.
#[allow(clippy::too_many_arguments)]
fn spawn_bridge(
    listener: tokio::net::TcpListener,
    token: String,
    socket: PathBuf,
    root: PathBuf,
    allowed: PathBuf,
    server_url: String,
    config: PathBuf,
    roots: Arc<[PathBuf]>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let http = crate::cloud_http::Client::connect().ok();
        let permits = Arc::new(tokio::sync::Semaphore::new(8));
        let mut clients = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                _=clients.join_next(),if !clients.is_empty()=>{},
                accepted=listener.accept()=>{
                    let Ok((stream,_))=accepted else{break};let Ok(permit)=permits.clone().try_acquire_owned()else{continue};
                    let token=token.clone();let socket=socket.clone();let root=root.clone();let allowed=allowed.clone();
                    let http=http.clone(); let server_url=server_url.clone(); let config=config.clone(); let roots=roots.clone();
                    clients.spawn(async move {
                        let _permit=permit;
                        #[cfg_attr(not(unix), allow(unused_mut))]
                        let (read,mut write)=stream.into_split();let mut reader=BufReader::new(read);
                        let Ok(Some(launch))=tokio::time::timeout(Duration::from_secs(5),handshake(&mut reader,&token,&allowed)).await else{return};
                        let Ok(key)=session_key(&launch.provider,&launch.cwd,launch.env.get("MULTICA_TASK_ID").map(String::as_str)) else {
                            log::warn!("Multica runtime connection has no task identity; not launching");
                            return;
                        };
                        let legacy_root=root.join(".runtime-sessions").join(&key);
                        let result:Result<(),String>=async {
                            let pins=PinPaths::new(&config,&legacy_root,&key,&roots).map_err(|e|e.to_string())?;
                            match pinned_destination(&pins,&launch.provider,&config,&roots).map_err(|e|e.to_string())? {
                                Destination::Unavailable=>Err("Provider is unavailable".into()),
                                Destination::Cli(program)=>{
                                    let bin=host_state::host_bin(&config,&roots).map_err(|e|e.to_string())?;
                                    #[cfg(unix)]
                                    {forward_cli(&program,None,&launch,&bin,&roots,&mut reader,&mut write).await}
                                    #[cfg(windows)]
                                    {let _ = (program, bin); Err("Multica container CLI bridge requires Unix".into())}
                                },
                                Destination::Gateway{program,model}=>{
                                    let profile=gateway_profiles(&config,&roots).map_err(|e|e.to_string())?.join(&key);
                                    let gateway=catboss::Launch::with_profile(profile,model).map_err(|e|e.to_string())?;
                                    let bin=host_state::host_bin(&config,&roots).map_err(|e|e.to_string())?;
                                    #[cfg(unix)]
                                    {forward_cli(&program,Some(&gateway),&launch,&bin,&roots,&mut reader,&mut write).await}
                                    #[cfg(windows)]
                                    {let _ = (program, gateway, bin); Err("Multica container CLI bridge requires Unix".into())}
                                },
                                Destination::Desktop=>{
                                    let credential=task_credential(&config,&roots,&launch.env)?;
                                    let session_root=desktop_session_root(&config,&roots,&key)?;
                                    let local=muster_local::connect(&socket).await.map_err(|e|e.to_string())?;
                                    let run = launch.env.get("MULTICA_TASK_ID").ok_or("Missing Multica run")?;
                                    let host = muster_acp::NativeHost::new(muster_rpc::Client::new(local), &launch.provider, session_root, credential);
                                    let issue=http.and_then(|http|muster_acp::TaskIssue::new(&server_url,&launch.env,http));
                                    log::info!("Multica native assignment: task-scoped issue reader configured={}", issue.is_some());
                                    let host = Arc::new(host.with_multica_run(run.clone()).with_issue_reader(issue));
                                    let cwd=launch.cwd.to_string_lossy().into_owned();
                                    if launch.provider=="codex"{muster_acp::scheduler::codex(reader,write,host,cwd,&launch.args).await}else{muster_acp::scheduler::claude(reader,write,host,cwd,&launch.args).await}.map_err(|e|e.to_string())
                                }
                            }
                        }.await;
                        // Protocol and argv can contain credentials; never log raw errors.
                        if result.is_err(){log::warn!("Multica runtime connection ended without a successful protocol result");}
                    });
                }
            }
        }
    })
}
/// The launcher a desktop-routed task runs Multica through. It holds the
/// task's credentials, so it is kept in the host-only store, and it runs the
/// host-only CLI, never a copy in the data root the container can replace
/// (ADR 0014).
fn task_credential(
    config: &Path,
    roots: &[PathBuf],
    env: &HashMap<String, String>,
) -> Result<Option<Arc<muster_acp::TaskCredential>>, String> {
    let cli = host_state::host_cli(config, roots).map_err(|e| e.to_string())?;
    let store = host_state::credentials(config, roots).map_err(|e| e.to_string())?;
    muster_acp::TaskCredential::create(&store, &cli, env)
}
/// Where one desktop-routed task keeps its session bindings: the host-only
/// store. Bindings that daemons before archived ADR 0379 wrote in the data root name a
/// native session and directory a task could have rewritten; they are never
/// read, so such a task cannot resume and has to be started again.
fn desktop_session_root(config: &Path, roots: &[PathBuf], key: &str) -> Result<PathBuf, String> {
    Ok(host_state::sessions(config, roots)
        .map_err(|e| e.to_string())?
        .join(key))
}
#[cfg(unix)]
struct CliGroup(u32);
#[cfg(unix)]
impl Drop for CliGroup {
    fn drop(&mut self) {
        // The leader has not been reaped, so this owned process-group ID cannot
        // have been recycled. Never signal the daemon's own process group.
        unsafe {
            libc::kill(-(self.0 as i32), libc::SIGKILL);
        }
    }
}
/// The argv a relayed CLI runs with (ADR 0014).
///
/// [`codex_launch_supported`] accepts a Codex launch with no arguments because
/// the desktop route's adapter serves app-server for it. The bare CLI would
/// start its terminal UI instead, which exits at once without a terminal, so
/// the CLI and CatBoss routes run the `app-server` that launch stands for; its
/// transport defaults to stdio. Through CatBoss, Claude's own `--model` is
/// removed so the route's model is the only one.
#[cfg(unix)]
fn relayed_args(launch: &Launch, gateway: bool) -> Vec<String> {
    match launch.provider.as_str() {
        "codex" if launch.args.is_empty() => vec!["app-server".into()],
        "claude" if gateway => catboss::without_model(&launch.args),
        _ => launch.args.clone(),
    }
}

/// Relay one task to a CLI. With a CatBoss `gateway` the child gets the
/// gateway's private profile and the route's model; personal provider
/// credentials and Claude's own `--model` are removed (ADR 0014). Its `PATH`
/// starts with the host-only `bin` and searches no directory in `roots`, which
/// the container can write (ADR 0014).
#[cfg(unix)]
async fn forward_cli<R: tokio::io::AsyncRead + Unpin, W: tokio::io::AsyncWrite + Unpin>(
    program: &Path,
    gateway: Option<&catboss::Launch>,
    launch: &Launch,
    bin: &Path,
    roots: &[PathBuf],
    reader: &mut R,
    write: &mut W,
) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let claude = launch.provider == "claude";
    let args = relayed_args(launch, gateway.is_some());
    let mut command = tokio::process::Command::new(program);
    command
        .args(&args)
        .current_dir(&launch.cwd)
        .envs(&launch.env)
        .env(
            "PATH",
            host_state::forwarded_path(bin, std::env::var_os("PATH").as_deref(), roots),
        )
        .process_group(0)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    if let Some(gateway) = gateway {
        gateway.configure_relayed(&mut command, claude);
    }
    let mut child = command.spawn().map_err(|_| "CLI launch failed")?;
    let group = CliGroup(child.id().ok_or("CLI exited before ownership")?);
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let input = async move {
        let result = tokio::io::copy(reader, &mut stdin).await;
        let _ = stdin.shutdown().await;
        drop(stdin);
        result
    };
    let output = tokio::io::copy(&mut stdout, write);
    tokio::pin!(input, output);
    tokio::select! { _= &mut output=>{}, _= &mut input=>{let _=output.await;} }
    drop(group);
    let _ = child.wait().await;
    Ok(())
}

#[cfg(not(unix))]
pub(super) async fn ensure(
    _: &Manager,
    _: &Config,
    _: &Path,
    _: &str,
    _: &str,
) -> Result<(), Error> {
    Err(Error::Unavailable(muster_agent::display!(
        daemon_errors::APPLE_CONTAINER_REQUIRES_MACOS
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    fn encoded(s: &str) -> String {
        base64::engine::general_purpose::STANDARD.encode(s)
    }
    #[cfg(unix)]
    #[tokio::test]
    async fn cli_fallback_preserves_protocol_arguments_directory_and_environment() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let script = root.path().join("fixture-cli");
        std::fs::write(
            &script,
            "#!/bin/sh\nprintf '%s\\n' \"$PWD\" \"$MULTICA_TASK_ID\" \"$1\" \"$2\"\ncat\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let cwd = root.path().canonicalize().unwrap();
        let launch = Launch {
            provider: "codex".into(),
            cwd: cwd.clone(),
            args: vec!["app-server".into(), "literal argument".into()],
            env: HashMap::from([("MULTICA_TASK_ID".into(), "fixture-task".into())]),
        };
        let selected = native_runtime::destination(Some(false), Some(script.clone())).unwrap();
        let Destination::Cli(program) = selected else {
            panic!("expected CLI fallback")
        };
        let mut input = &b"{\"id\":1}\n"[..];
        let mut output = Vec::new();
        forward_cli(
            &program,
            None,
            &launch,
            &root.path().join("host-bin"),
            &[],
            &mut input,
            &mut output,
        )
        .await
        .unwrap();
        assert_eq!(
            String::from_utf8(output).unwrap(),
            format!(
                "{}\nfixture-task\napp-server\nliteral argument\n{{\"id\":1}}\n",
                cwd.display()
            )
        );
    }
    /// An executable file that passes the native-executable check without
    /// being runnable.
    #[cfg(unix)]
    fn native_fixture(path: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(path, b"\xcf\xfa\xed\xfe").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_path_buf()
    }

    /// One task's pin paths in a fixture: the host-only store beside
    /// `state/multica.json`, the legacy record inside the `data` root.
    #[cfg(unix)]
    fn pin_paths(state: &Path, data: &Path, key: &str) -> PinPaths {
        let session_root = data.join(".runtime-sessions").join(key);
        PinPaths::new(
            &state.join("multica.json"),
            &session_root,
            key,
            &[data.to_path_buf()],
        )
        .unwrap()
    }

    /// Plant a legacy record the way a container could.
    #[cfg(unix)]
    fn plant(paths: &PinPaths, record: &str) {
        std::fs::create_dir_all(paths.legacy.parent().unwrap()).unwrap();
        std::fs::write(&paths.legacy, record).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_pinned_task_keeps_its_destination_when_the_route_changes() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (state, data) = (dir.path().join("state"), dir.path().join("data"));
        let roots = [data.clone()];
        let cli = native_fixture(&dir.path().join("fixture-cli"));
        let other = native_fixture(&dir.path().join("fixture-other-cli"));

        let desktop = pin_paths(&state, &data, "desktop-task");
        assert_eq!(
            pin(
                &desktop,
                &roots,
                || Ok(Destination::Desktop),
                Vec::new,
                || Some(true)
            )
            .unwrap(),
            Destination::Desktop
        );
        // The pin is kept on the host only, in a private directory.
        assert_eq!(
            std::fs::read_to_string(&desktop.private).unwrap(),
            "desktop"
        );
        assert_eq!(desktop.private.parent(), Some(&*state.join("multica-pins")));
        let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(desktop.private.parent().unwrap()), 0o700);
        assert_eq!(mode(&desktop.private), 0o600);
        assert!(!data.exists(), "the mounted data root holds no pin");
        // New tasks now go to a CLI; this one stays on its desktop app ...
        let now_cli = || Ok(Destination::Cli(other.clone()));
        assert_eq!(
            pin(&desktop, &roots, now_cli, Vec::new, || Some(true)).unwrap(),
            Destination::Desktop
        );
        // ... and is refused, not moved, once that app is gone.
        assert!(matches!(
            pin(&desktop, &roots, now_cli, Vec::new, || Some(false)),
            Err(Error::Unavailable(_))
        ));
        assert!(matches!(
            pin(&desktop, &roots, now_cli, Vec::new, || None),
            Err(Error::Unavailable(_))
        ));

        let task = pin_paths(&state, &data, "cli-task");
        assert_eq!(
            pin(
                &task,
                &roots,
                || Ok(Destination::Cli(cli.clone())),
                Vec::new,
                || Some(false)
            )
            .unwrap(),
            Destination::Cli(cli.clone())
        );
        assert_eq!(
            std::fs::read_to_string(&task.private).unwrap(),
            format!("cli:{}", cli.display())
        );
        for now in [
            Destination::Desktop,
            Destination::Cli(other.clone()),
            Destination::Gateway {
                program: other.clone(),
                model: "example/coding".into(),
            },
            Destination::Unavailable,
        ] {
            assert_eq!(
                pin(&task, &roots, || Ok(now.clone()), Vec::new, || Some(true)).unwrap(),
                Destination::Cli(cli.clone())
            );
        }
        std::fs::remove_file(&cli).unwrap();
        assert!(matches!(
            pin(
                &task,
                &roots,
                || Ok(Destination::Desktop),
                Vec::new,
                || Some(true)
            ),
            Err(Error::Unavailable(_))
        ));

        // An unavailable route pins nothing; the next available one does.
        let waiting = pin_paths(&state, &data, "waiting-task");
        assert_eq!(
            pin(
                &waiting,
                &roots,
                || Ok(Destination::Unavailable),
                Vec::new,
                || Some(true)
            )
            .unwrap(),
            Destination::Unavailable
        );
        assert!(!waiting.private.exists());
        assert_eq!(
            pin(
                &waiting,
                &roots,
                || Ok(Destination::Desktop),
                Vec::new,
                || Some(true)
            )
            .unwrap(),
            Destination::Desktop
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_catboss_pin_round_trips_and_is_unreadable_to_older_daemons() {
        let dir = tempfile::tempdir().unwrap();
        let (state, data) = (dir.path().join("state"), dir.path().join("data"));
        let roots = [data.clone()];
        let program = native_fixture(&dir.path().join("fixture-codex"));
        let gateway = Destination::Gateway {
            program: program.clone(),
            model: "example/coding".into(),
        };
        let record = pin_record(&gateway).unwrap();
        // A daemon before archived ADR 0374 reads exactly these two shapes and refuses
        // every other record as unreadable.
        assert_ne!(record, "desktop");
        assert!(!record.starts_with("cli:"));
        let task = pin_paths(&state, &data, "task");
        assert_eq!(
            pin(
                &task,
                &roots,
                || Ok(gateway.clone()),
                Vec::new,
                || Some(true)
            )
            .unwrap(),
            gateway
        );
        assert_eq!(
            pin(
                &task,
                &roots,
                || Ok(Destination::Desktop),
                Vec::new,
                || Some(true)
            )
            .unwrap(),
            gateway
        );

        // The records written before archived ADR 0374 still read.
        assert_eq!(
            read_pin("desktop", &roots, || Some(true)).unwrap(),
            Destination::Desktop
        );
        assert_eq!(
            read_pin(&format!("cli:{}", program.display()), &roots, || Some(true)).unwrap(),
            Destination::Cli(program.clone())
        );

        // Every program record needs an absolute native executable outside
        // the roots the container can write.
        let script = dir.path().join("fixture-script");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        std::fs::create_dir_all(data.join("bin")).unwrap();
        let mounted = native_fixture(&data.join("bin/codex"));
        let record = |route: &str, program: &Path, model: &str| {
            serde_json::json!({"route": route, "program": program, "model": model}).to_string()
        };
        for bad in [
            String::new(),
            "Desktop".into(),
            "{}".into(),
            record("future-route", &program, "example/coding"),
            record("catboss", &program, "-x"),
            record("catboss", &program, ""),
            record("catboss", Path::new("fixture-codex"), "example/coding"),
            record("catboss", &script, "example/coding"),
            record("catboss", &mounted, "example/coding"),
            record("catboss", &dir.path().join("missing"), "example/coding"),
            "cli:fixture-codex".into(),
            format!("cli:{}", script.display()),
            format!("cli:{}", mounted.display()),
        ] {
            assert!(read_pin(&bad, &roots, || Some(true)).is_err(), "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn legacy_pins_are_verified_once_and_then_kept_on_the_host() {
        use std::os::unix::fs::symlink;
        let dir = tempfile::tempdir().unwrap();
        let (state, data) = (dir.path().join("state"), dir.path().join("data"));
        let roots = [data.clone(), data.join("workspaces")];
        let cli = native_fixture(&dir.path().join("fixture-cli"));
        let script = dir.path().join("fixture-script");
        std::fs::write(&script, "#!/bin/sh\n").unwrap();
        std::fs::create_dir_all(data.join("workspaces/w")).unwrap();
        let mounted = native_fixture(&data.join("workspaces/w/codex"));
        let known = || vec![cli.clone()];
        let new_task = || Ok(Destination::Desktop);
        let catboss = |program: &Path| {
            serde_json::json!({"route": "catboss", "program": program, "model": "example/coding"})
                .to_string()
        };

        // Planted records are refused and never copied to the host: a native
        // program the provider would not run (a shell would run the task's
        // own `app-server` script), a script, a program in a mounted root,
        // a relative path, and records that are not files.
        let planted = [
            "cli:/bin/sh".to_string(),
            catboss(Path::new("/bin/sh")),
            format!("cli:{}", script.display()),
            format!("cli:{}", mounted.display()),
            "cli:fixture-cli".into(),
            "unreadable".into(),
            "x".repeat(32 * 1024),
        ];
        for (n, record) in planted.iter().enumerate() {
            let paths = pin_paths(&state, &data, &format!("planted-{n}"));
            plant(&paths, record);
            assert!(
                pin(&paths, &roots, new_task, known, || Some(true)).is_err(),
                "{record}"
            );
            assert!(!paths.private.exists(), "{record}");
        }
        let target = pin_paths(&state, &data, "link-target");
        plant(&target, "desktop");
        let linked = pin_paths(&state, &data, "planted-link");
        std::fs::create_dir_all(linked.legacy.parent().unwrap()).unwrap();
        symlink(&target.legacy, &linked.legacy).unwrap();
        assert!(pin(&linked, &roots, new_task, known, || Some(true)).is_err());
        assert!(!linked.private.exists());
        let fifo = pin_paths(&state, &data, "planted-fifo");
        std::fs::create_dir_all(fifo.legacy.parent().unwrap()).unwrap();
        let path = std::ffi::CString::new(fifo.legacy.as_os_str().as_encoded_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(path.as_ptr(), 0o600) }, 0);
        assert!(pin(&fifo, &roots, new_task, known, || Some(true)).is_err());

        // A valid legacy pin migrates once, whatever new tasks take now ...
        let migrated = pin_paths(&state, &data, "legacy-cli");
        plant(&migrated, &format!("cli:{}", cli.display()));
        assert_eq!(
            pin(&migrated, &roots, new_task, known, || Some(true)).unwrap(),
            Destination::Cli(cli.clone())
        );
        assert_eq!(
            std::fs::read_to_string(&migrated.private).unwrap(),
            format!("cli:{}", cli.display())
        );
        // ... and the mounted copy is never read again.
        for record in ["desktop", "cli:/bin/sh", "unreadable"] {
            plant(&migrated, record);
            assert_eq!(
                pin(&migrated, &roots, new_task, known, || Some(true)).unwrap(),
                Destination::Cli(cli.clone())
            );
        }
        let gateway = pin_paths(&state, &data, "legacy-catboss");
        plant(&gateway, &catboss(&cli));
        assert_eq!(
            pin(&gateway, &roots, new_task, known, || Some(true)).unwrap(),
            Destination::Gateway {
                program: cli.clone(),
                model: "example/coding".into()
            }
        );
        let desktop = pin_paths(&state, &data, "legacy-desktop");
        plant(&desktop, "desktop");
        assert_eq!(
            pin(
                &desktop,
                &roots,
                || Ok(Destination::Cli(cli.clone())),
                known,
                || Some(true)
            )
            .unwrap(),
            Destination::Desktop
        );
        assert_eq!(
            std::fs::read_to_string(&desktop.private).unwrap(),
            "desktop"
        );

        // A record planted after a task was pinned cannot override it.
        let pinned = pin_paths(&state, &data, "pinned");
        assert_eq!(
            pin(
                &pinned,
                &roots,
                || Ok(Destination::Cli(cli.clone())),
                known,
                || Some(true)
            )
            .unwrap(),
            Destination::Cli(cli.clone())
        );
        plant(&pinned, "desktop");
        assert_eq!(
            pin(&pinned, &roots, new_task, known, || Some(true)).unwrap(),
            Destination::Cli(cli.clone())
        );
        // Nor can a link in the host-only store.
        let swapped = pin_paths(&state, &data, "swapped");
        symlink(&desktop.private, &swapped.private).unwrap();
        assert!(pin(&swapped, &roots, new_task, known, || Some(true)).is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_custom_route_pins_and_forwards_to_the_chosen_executable() {
        let root = tempfile::tempdir().unwrap();
        let cwd = root.path().canonicalize().unwrap();
        let data = root.path().join("data");
        let roots = [data.clone()];
        // The stored route names a real native executable that relays its input.
        let config = root.path().join("multica.json");
        let mut c = Config::default();
        c.set_route(
            "codex",
            &native_runtime::Route {
                kind: native_runtime::RouteKind::Custom,
                custom_path: "/bin/cat".into(),
                ..Default::default()
            },
        );
        std::fs::write(&config, serde_json::to_vec(&c).unwrap()).unwrap();
        let task = pin_paths(root.path(), &data, "task");
        assert_eq!(
            pinned_destination(&task, "codex", &config, &roots).unwrap(),
            Destination::Cli("/bin/cat".into())
        );
        // A legacy pin naming the program the route selects migrates; one
        // naming any other program is refused.
        let legacy = pin_paths(root.path(), &data, "legacy-task");
        plant(&legacy, "cli:/bin/cat");
        assert_eq!(
            pinned_destination(&legacy, "codex", &config, &roots).unwrap(),
            Destination::Cli("/bin/cat".into())
        );
        let planted = pin_paths(root.path(), &data, "planted-task");
        plant(&planted, "cli:/bin/sh");
        assert!(pinned_destination(&planted, "codex", &config, &roots).is_err());
        // The pin holds after the stored configuration becomes unreadable;
        // a task without a pin is then refused.
        std::fs::write(&config, "not json").unwrap();
        assert_eq!(
            pinned_destination(&task, "codex", &config, &roots).unwrap(),
            Destination::Cli("/bin/cat".into())
        );
        let other = pin_paths(root.path(), &data, "other-task");
        assert!(pinned_destination(&other, "codex", &config, &roots).is_err());
        // A custom program inside a mounted root is never selected.
        std::fs::create_dir_all(data.join("bin")).unwrap();
        let mounted = native_fixture(&data.join("bin/codex"));
        c.set_route(
            "codex",
            &native_runtime::Route {
                kind: native_runtime::RouteKind::Custom,
                custom_path: mounted,
                ..Default::default()
            },
        );
        std::fs::write(&config, serde_json::to_vec(&c).unwrap()).unwrap();
        assert_eq!(
            pinned_destination(&other, "codex", &config, &roots).unwrap(),
            Destination::Unavailable
        );
        assert!(!other.private.exists());
        // `-` keeps `cat` relaying its input: an argumentless Codex launch
        // would run `app-server` (see `relayed_args`).
        let launch = Launch {
            provider: "codex".into(),
            cwd,
            args: vec!["-".into()],
            env: HashMap::from([("MULTICA_TASK_ID".into(), "fixture-task".into())]),
        };
        let mut input = &b"{\"id\":1}\n"[..];
        let mut output = Vec::new();
        forward_cli(
            Path::new("/bin/cat"),
            None,
            &launch,
            &root.path().join("host-bin"),
            &roots,
            &mut input,
            &mut output,
        )
        .await
        .unwrap();
        assert_eq!(output, b"{\"id\":1}\n");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn catboss_forwarding_uses_a_private_profile_and_the_route_model() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let script = root.path().join("fixture-cli");
        std::fs::write(
            &script,
            "#!/bin/sh\nprintf '%s\\n' \"${CODEX_HOME:-}\" \"${CLAUDE_CONFIG_DIR:-}\" \"${ANTHROPIC_BASE_URL:-}\" \"${ANTHROPIC_API_KEY:-}\" \"$MULTICA_TASK_ID\"\nfor a in \"$@\"; do printf '[%s]\\n' \"$a\"; done\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let profile = root.path().join("profile");
        let gateway =
            catboss::Launch::with_profile(profile.clone(), "example/coding".into()).unwrap();
        assert!(profile.is_dir());
        let run = |provider: &str, args: &[&str]| {
            let launch = Launch {
                provider: provider.into(),
                cwd: root.path().canonicalize().unwrap(),
                args: args.iter().map(|a| a.to_string()).collect(),
                env: HashMap::from([("MULTICA_TASK_ID".into(), "fixture-task".into())]),
            };
            let script = script.clone();
            let gateway = &gateway;
            let root = root.path().to_path_buf();
            async move {
                let mut output = Vec::new();
                forward_cli(
                    &script,
                    Some(gateway),
                    &launch,
                    &root.join("host-bin"),
                    &[],
                    &mut &b""[..],
                    &mut output,
                )
                .await
                .unwrap();
                String::from_utf8(output).unwrap()
            }
        };
        let profile = profile.display().to_string();

        let codex = run("codex", &["app-server"]).await;
        let lines: Vec<&str> = codex.lines().collect();
        assert_eq!(lines[0], profile);
        assert_eq!(lines[1], "");
        assert_eq!(lines[4], "fixture-task");
        assert_eq!(lines[5], "[app-server]");
        for needle in ["[model_provider=\"catboss\"]", "[model=\"example/coding\"]"] {
            assert!(lines.contains(&needle), "{needle} missing: {codex}");
        }

        let claude = run(
            "claude",
            &["--input-format", "stream-json", "--model", "fixture-other"],
        )
        .await;
        let lines: Vec<&str> = claude.lines().collect();
        assert_eq!(lines[0], "", "Codex's profile must not leak into Claude");
        assert_eq!(lines[1], profile);
        assert!(lines[2].starts_with("http://127.0.0.1:"), "{claude}");
        assert_eq!(lines[3], "catboss-muster");
        assert!(!claude.contains("fixture-other"), "{claude}");
        assert_eq!(lines.iter().filter(|l| **l == "[--model]").count(), 1);
        let model = lines.iter().position(|l| *l == "[--model]").unwrap();
        assert_eq!(lines[model + 1], "[example/coding]");
        assert!(lines.contains(&"[--bare]"));
        assert!(lines.contains(&"[stream-json]"));
    }

    /// The handshake accepts a Codex launch with no arguments, which the
    /// desktop route serves as app-server. The CLI and CatBoss routes must
    /// run `app-server` for it too, not the bare CLI's terminal UI.
    #[cfg(unix)]
    #[tokio::test]
    async fn an_argumentless_codex_launch_runs_the_app_server_on_cli_routes() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let script = root.path().join("fixture-cli");
        std::fs::write(
            &script,
            "#!/bin/sh\nfor a in \"$@\"; do printf '[%s]\\n' \"$a\"; done\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let gateway =
            catboss::Launch::with_profile(root.path().join("profile"), "example/coding".into())
                .unwrap();
        let launch = Launch {
            provider: "codex".into(),
            cwd: root.path().canonicalize().unwrap(),
            args: Vec::new(),
            env: HashMap::from([("MULTICA_TASK_ID".into(), "fixture-task".into())]),
        };
        for (route, gateway) in [("cli", None), ("catboss", Some(&gateway))] {
            let mut output = Vec::new();
            forward_cli(
                &script,
                gateway,
                &launch,
                &root.path().join("host-bin"),
                &[],
                &mut &b""[..],
                &mut output,
            )
            .await
            .unwrap();
            let output = String::from_utf8(output).unwrap();
            let lines: Vec<&str> = output.lines().collect();
            assert_eq!(lines.first(), Some(&"[app-server]"), "{route}: {output}");
            assert_eq!(
                lines.iter().filter(|l| **l == "[app-server]").count(),
                1,
                "{route}: {output}"
            );
        }
        // A launch that names its subcommand is forwarded unchanged.
        let named = Launch {
            args: vec!["app-server".into(), "--listen".into(), "stdio://".into()],
            ..launch
        };
        assert_eq!(relayed_args(&named, true), named.args);
    }

    /// ADR 0014, live and without a model request: a CatBoss route resolved
    /// the way the bridge resolves a new task, relayed by `forward_cli` to
    /// this Mac's native CLIs. Codex's app-server starts a thread on the
    /// route's model, both for an explicit `app-server --listen stdio://` and
    /// for a launch with no arguments; Claude's stream-json answers
    /// `initialize` with its own `--model` replaced. Run with
    /// `MUSTER_LIVE_CATBOSS=1 cargo test -p musterd catboss_live -- --ignored`.
    #[cfg(unix)]
    #[tokio::test]
    #[ignore = "requires the CatBoss gateway and native CLIs on this Mac"]
    async fn catboss_live_relay_starts_the_native_clis_on_the_route_model() {
        use tokio::io::AsyncWriteExt;
        if std::env::var("MUSTER_LIVE_CATBOSS").as_deref() != Ok("1") {
            eprintln!("MUSTER_LIVE_CATBOSS is not 1; skipping the live CatBoss check");
            return;
        }
        let cases: [(&str, &str, &[&str]); 3] = [
            (
                "codex",
                "codex/gpt-5.6-luna",
                &["app-server", "--listen", "stdio://"],
            ),
            ("codex", "codex/gpt-5.6-luna", &[]),
            (
                "claude",
                "claude/claude-haiku-5-5",
                &[
                    "--print",
                    "--verbose",
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                    "--model",
                    "fixture-other",
                ],
            ),
        ];
        for (provider, model, args) in cases {
            let dir = tempfile::tempdir().unwrap();
            let root = dir.path().canonicalize().unwrap();
            let route = native_runtime::Route {
                kind: native_runtime::RouteKind::Catboss,
                catboss_model: model.into(),
                ..Default::default()
            };
            let Destination::Gateway {
                program,
                model: routed,
            } = destination(provider, Some(&route), &[root.join("data")]).unwrap()
            else {
                panic!("{provider}: a CatBoss route is not a gateway destination");
            };
            assert_eq!(routed, model);
            let gateway = catboss::Launch::with_profile(root.join("profile"), routed).unwrap();
            let cwd = root.join("work");
            std::fs::create_dir_all(&cwd).unwrap();
            let launch = Launch {
                provider: provider.into(),
                cwd: cwd.clone(),
                args: args.iter().map(|a| a.to_string()).collect(),
                env: HashMap::from([("MULTICA_TASK_ID".into(), "live-task".into())]),
            };
            let (ours, theirs) = tokio::io::duplex(1 << 20);
            let (mut their_read, mut their_write) = tokio::io::split(theirs);
            let (our_read, mut our_write) = tokio::io::split(ours);
            let bin = root.join("host-bin");
            let relay = forward_cli(
                &program,
                Some(&gateway),
                &launch,
                &bin,
                &[],
                &mut their_read,
                &mut their_write,
            );
            let drive = async move {
                let mut lines = BufReader::new(our_read).lines();
                let mut send = async |frame: serde_json::Value| {
                    our_write
                        .write_all(format!("{frame}\n").as_bytes())
                        .await
                        .unwrap();
                };
                // The answer to request `id`, skipping notifications.
                let mut answer = async |id: &str| loop {
                    let line = lines.next_line().await.unwrap().unwrap_or_else(|| {
                        panic!("{provider} {args:?} exited before answering request {id}")
                    });
                    let frame: serde_json::Value = serde_json::from_str(&line).unwrap();
                    let key = if provider == "codex" {
                        frame
                            .get("method")
                            .is_none()
                            .then(|| frame["id"].to_string())
                    } else {
                        (frame["type"] == "control_response")
                            .then(|| frame["response"]["request_id"].as_str().map(str::to_owned))
                            .flatten()
                    };
                    if key.as_deref() == Some(id) {
                        return frame;
                    }
                };
                let answered = if provider == "codex" {
                    send(serde_json::json!({"id":1,"method":"initialize","params":{
                        "clientInfo":{"name":"muster","title":"Muster","version":"0.1.0"},
                        "capabilities":{"experimentalApi":true}}}))
                    .await;
                    let initialized = answer("1").await;
                    assert!(initialized.get("error").is_none(), "{initialized}");
                    send(serde_json::json!({"method":"initialized","params":{}})).await;
                    send(serde_json::json!({"id":2,"method":"thread/start","params":{
                        "cwd":cwd,"approvalPolicy":"never","sandbox":"read-only"}}))
                    .await;
                    answer("2").await
                } else {
                    send(
                        serde_json::json!({"type":"control_request","request_id":"live-1",
                        "request":{"subtype":"initialize","hooks":{}}}),
                    )
                    .await;
                    answer("live-1").await
                };
                our_write.shutdown().await.unwrap();
                answered
            };
            let (relayed, answered) = tokio::time::timeout(Duration::from_secs(60), async {
                tokio::join!(relay, drive)
            })
            .await
            .unwrap_or_else(|_| panic!("{provider} {args:?}: the relay did not finish"));
            relayed.unwrap();
            if provider == "codex" {
                let result = &answered["result"];
                assert!(answered.get("error").is_none(), "{answered}");
                assert_eq!(result["model"], model, "{answered}");
                assert_eq!(result["modelProvider"], "catboss", "{answered}");
                assert!(result["thread"]["id"].is_string(), "{answered}");
            } else {
                assert_eq!(answered["response"]["subtype"], "success", "{answered}");
            }
            eprintln!("{provider} {args:?}: relayed CatBoss launch answered on {model}");
        }
    }

    #[tokio::test]
    async fn bridge_requires_token_provider_directory_and_bounded_launch() {
        let root = tempfile::tempdir().unwrap();
        let valid = format!(
            "fixture-token\nMUSTER_NATIVE_V1\ncodex\n{}\n1\n{}\nMULTICA_TASK_ID=fixture-task\n\n",
            encoded(root.path().to_str().unwrap()),
            encoded("app-server")
        );
        let mut reader = BufReader::new(valid.as_bytes());
        let launch = handshake(&mut reader, "fixture-token", root.path())
            .await
            .unwrap();
        assert_eq!(launch.provider, "codex");
        assert_eq!(launch.env["MULTICA_TASK_ID"], "fixture-task");
        for bad in [
            valid.replacen("fixture-token", "wrong", 1),
            valid.replacen("codex", "kiro", 1),
            valid.replace("MULTICA_TASK_ID=fixture-task", "PATH=/tmp"),
            valid.replace("\n1\n", "\n999\n"),
        ] {
            assert!(
                handshake(
                    &mut BufReader::new(bad.as_bytes()),
                    "fixture-token",
                    root.path()
                )
                .await
                .is_none()
            );
        }
    }

    /// Build one complete bridge handshake for the given provider, directory,
    /// argv and task environment.
    #[cfg(unix)]
    fn handshake_payload(
        token: &str,
        provider: &str,
        cwd: &Path,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> Vec<u8> {
        let mut text = format!(
            "{token}\nMUSTER_NATIVE_V1\n{provider}\n{}\n{}\n",
            encoded(&cwd.to_string_lossy()),
            args.len()
        );
        for arg in args {
            text.push_str(&encoded(arg));
            text.push('\n');
        }
        for (name, value) in env {
            text.push_str(&format!("{name}={value}\n"));
        }
        text.push('\n');
        text.into_bytes()
    }

    #[cfg(unix)]
    async fn handshake_with(
        root: &Path,
        provider: &str,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> Option<Launch> {
        let payload = handshake_payload("fixture-token", provider, root, args, env);
        handshake(
            &mut BufReader::new(payload.as_slice()),
            "fixture-token",
            root,
        )
        .await
    }

    /// The bridge gate must equal what `muster_acp::scheduler::codex` serves, so
    /// the adapter never receives a launch it refuses and the bridge never
    /// refuses one the adapter would accept.
    #[cfg(unix)]
    #[tokio::test]
    async fn handshake_accepts_exactly_the_adapter_launch_shapes() {
        let root = tempfile::tempdir().unwrap();
        for args in [
            &[][..],
            &["app-server"][..],
            &["app-server", "--listen", "stdio://"][..],
        ] {
            assert!(
                handshake_with(root.path(), "codex", args, &[])
                    .await
                    .is_some(),
                "{args:?}"
            );
        }
        for args in [
            &["app-server", "--listen", "tcp://0.0.0.0:1"][..],
            &["--full-auto"][..],
            &["exec"][..],
        ] {
            assert!(
                handshake_with(root.path(), "codex", args, &[])
                    .await
                    .is_none(),
                "{args:?}"
            );
        }
        // Claude needs stream-json input to speak this protocol at all.
        assert!(
            handshake_with(
                root.path(),
                "claude",
                &["--input-format", "stream-json"],
                &[]
            )
            .await
            .is_some()
        );
        assert!(
            handshake_with(
                root.path(),
                "claude",
                &["--output-format", "stream-json"],
                &[]
            )
            .await
            .is_none()
        );
    }

    #[test]
    fn session_keys_require_a_task_identity_and_separate_tasks() {
        let cwd = Path::new("/tmp/workspaces/task");
        let first = session_key("codex", cwd, Some("task-a")).unwrap();
        assert_eq!(first.len(), 64);
        assert!(first.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_ne!(first, session_key("codex", cwd, Some("task-b")).unwrap());
        assert_ne!(first, session_key("claude", cwd, Some("task-a")).unwrap());
        assert_ne!(
            first,
            session_key("codex", Path::new("/tmp/workspaces/other"), Some("task-a")).unwrap()
        );
        for missing in [None, Some(""), Some("   ")] {
            assert!(matches!(
                session_key("codex", cwd, missing),
                Err(Error::Unavailable(_))
            ));
        }
    }

    #[test]
    fn gateway_must_be_a_private_container_address() {
        assert!(gateway_address("192.168.64.1").is_ok());
        assert!(gateway_address("10.1.2.3").is_ok());
        // Test builds accept loopback so the listener runs on an ordinary host;
        // shipped builds keep the private-only rule (see `gateway_address`).
        assert!(gateway_address("127.0.0.1").is_ok());
        for rejected in ["8.8.8.8", "0.0.0.0", "::1", "container", ""] {
            assert!(gateway_address(rejected).is_err(), "{rejected}");
        }
    }

    /// Wait until the bridge drops a connection, or report that it stayed open.
    #[cfg(unix)]
    async fn closes_without_launch(port: u16, payload: Vec<u8>) -> bool {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect to the bridge listener");
        stream.write_all(&payload).await.expect("send handshake");
        let mut byte = [0u8; 1];
        match tokio::time::timeout(Duration::from_secs(3), stream.read(&mut byte)).await {
            Ok(Ok(0)) | Ok(Err(_)) => true,
            Ok(Ok(_)) | Err(_) => false,
        }
    }

    /// Full bridge path: listener on loopback, private token/wrapper files,
    /// the fake container's retired-alias cleanup, and rejected handshakes.
    #[cfg(unix)]
    #[tokio::test]
    async fn bridge_publishes_private_files_and_refuses_unbound_task_connections() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let host = dir.path();
        let data = host.join("data");
        let task_dir = data.join("workspaces/task-a");
        std::fs::create_dir_all(&task_dir).unwrap();
        let calls = host.join("container-calls");
        let container = host.join("container-fixture");
        std::fs::write(
            &container,
            format!(
                "#!/bin/sh\nset -eu\nprintf '%s\\n' \"$*\" >> {}\n",
                quote(&calls.to_string_lossy())
            ),
        )
        .unwrap();
        std::fs::set_permissions(&container, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut manager = Manager::new(host);
        manager.executable = Some(container);
        let c = Config {
            data_dir: data.to_string_lossy().into_owned(),
            container_name: "mlt".into(),
            ..Default::default()
        };

        // A crashed bridge's launchers are revoked by the helper the daemon
        // calls at startup: in the host-only store and where daemons before
        // archived ADR 0379 kept them, inside the data root.
        let config = host.join("multica.json");
        let roots = routes::mounted_roots(&c);
        let legacy = data.join(".runtime-credentials");
        std::fs::create_dir_all(&legacy).unwrap();
        let stale = [
            legacy.join(format!("multica-{}", "a".repeat(32))),
            host_state::credentials(&config, &roots)
                .unwrap()
                .join(format!("multica-{}", "c".repeat(32))),
        ];
        for launcher in &stale {
            std::fs::write(launcher, "#!/bin/sh\n").unwrap();
        }
        revoke_stale(&config, &c).unwrap();
        assert!(stale.iter().all(|launcher| !launcher.exists()));

        let (listener, port, token) = bind_bridge("127.0.0.1").await.unwrap();
        write_bridge_files(&c, "127.0.0.1", port, &token).unwrap();
        for name in ["bridge-token", "runtime-codex", "runtime-claude"] {
            let mode = std::fs::metadata(data.join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "{name} must stay private");
        }
        let codex = std::fs::read_to_string(data.join("runtime-codex")).unwrap();
        for needle in [
            format!("MUSTER_RUNTIME_PROVIDER={}", quote("codex")),
            format!("MUSTER_BRIDGE_HOST={}", quote("127.0.0.1")),
            format!("MUSTER_BRIDGE_PORT={port}"),
            "version-codex".into(),
            "bridge-token".into(),
            "runtime-command".into(),
        ] {
            assert!(
                codex.contains(&needle),
                "runtime-codex is missing {needle}: {codex}"
            );
        }
        let claude = std::fs::read_to_string(data.join("runtime-claude")).unwrap();
        assert!(claude.contains(&format!("MUSTER_RUNTIME_PROVIDER={}", quote("claude"))));
        assert!(
            std::fs::read_to_string(data.join("runtime-command"))
                .unwrap()
                .contains("MUSTER_NATIVE_V1")
        );

        // The fake container returns success and records the cleanup command.
        remove_legacy_alias(&manager, &c).await.unwrap();
        let recorded = std::fs::read_to_string(&calls).unwrap();
        assert!(
            recorded.contains("kiro-cli") && recorded.contains("MUSTER_BRIDGE"),
            "{recorded}"
        );

        let server = spawn_bridge(
            listener,
            token.clone(),
            host.join("musterd.sock"),
            data.clone(),
            data.clone(),
            "https://example.invalid".into(),
            config.clone(),
            roots.into(),
        );
        let task = [("MULTICA_TASK_ID", "task-a")];
        let in_root = task_dir.canonicalize().unwrap();
        let handshake = |provider: &str, cwd: &Path, env: &[(&str, &str)]| {
            handshake_payload(&token, provider, cwd, &["app-server"], env)
        };

        assert!(
            closes_without_launch(
                port,
                handshake_payload("wrong-token", "codex", &in_root, &["app-server"], &task)
            )
            .await
        );
        assert!(closes_without_launch(port, handshake("kiro", &in_root, &task)).await);
        assert!(closes_without_launch(port, handshake("codex", Path::new("/etc"), &task)).await);
        assert!(
            closes_without_launch(port, handshake("codex", &in_root, &[("PATH", "/tmp")])).await
        );
        assert!(closes_without_launch(port, handshake("codex", &in_root, &[])).await);
        assert!(
            closes_without_launch(
                port,
                handshake("codex", &in_root, &[("MULTICA_TASK_ID", "")])
            )
            .await
        );
        assert!(
            !data.join(".runtime-sessions").exists() && !host.join("multica-sessions").exists(),
            "a connection without a task identity must not create a session"
        );

        server.abort();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bridge_follows_a_changed_container_gateway() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let credentials = data.join(".runtime-credentials");
        std::fs::create_dir_all(&credentials).unwrap();
        let c = Config {
            data_dir: data.to_string_lossy().into_owned(),
            container_name: "mlt".into(),
            ..Default::default()
        };
        let socket = dir.path().join("musterd.sock");
        let config = dir.path().join("multica.json");

        // A live bridge still bound to the subnet the container network left.
        let stale = tokio::spawn(std::future::pending::<()>());
        let stale_task = stale.abort_handle();
        let mut bridge = Some(Bridge {
            gateway: "192.168.64.1".into(),
            context: bridge_context(&c),
            wrappers: None,
            task: stale,
        });
        let launcher = credentials.join(format!("multica-{}", "b".repeat(32)));
        std::fs::write(&launcher, "#!/bin/sh\n").unwrap();

        assert!(
            listen(&mut bridge, &c, &config, &socket, "127.0.0.1")
                .await
                .unwrap()
        );
        assert!(
            stale_task.is_finished(),
            "the unreachable listener must end"
        );
        assert!(!launcher.exists(), "its launchers must be revoked");
        let codex = std::fs::read_to_string(data.join("runtime-codex")).unwrap();
        assert!(codex.contains(&format!("MUSTER_BRIDGE_HOST={}", quote("127.0.0.1"))));
        let port: u16 = codex
            .split("MUSTER_BRIDGE_PORT=")
            .nth(1)
            .and_then(|rest| rest.split_whitespace().next())
            .and_then(|port| port.parse().ok())
            .unwrap();
        tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("the published port must be the new listener");

        // An unchanged gateway keeps the listener, its port and its token.
        let token = std::fs::read(data.join("bridge-token")).unwrap();
        assert!(
            !listen(&mut bridge, &c, &config, &socket, "127.0.0.1")
                .await
                .unwrap()
        );
        assert_eq!(std::fs::read(data.join("bridge-token")).unwrap(), token);
        assert_eq!(
            std::fs::read_to_string(data.join("runtime-codex")).unwrap(),
            codex
        );

        // A migrated root changes credential publication and the allowed root,
        // even when the gateway stays unchanged.
        let old_task = bridge.as_ref().unwrap().task.abort_handle();
        let next_root = dir.path().join("migrated");
        std::fs::create_dir_all(&next_root).unwrap();
        let mut migrated = c.clone();
        migrated.data_dir = next_root.to_string_lossy().into_owned();
        assert!(
            listen(&mut bridge, &migrated, &config, &socket, "127.0.0.1")
                .await
                .unwrap()
        );
        assert!(old_task.is_finished());
        assert!(next_root.join("bridge-token").is_file());
        assert!(bridge.as_ref().unwrap().wrappers.is_none());
        bridge.unwrap().task.abort();
    }
    /// What a task in the container could plant where daemons before ADR
    /// 0014 kept host launchers: a `multica` in the data root's `bin` and in
    /// its own workspace, each leaving `marker` when the host runs it.
    #[cfg(unix)]
    fn plant_launchers(data: &Path, workspace: &Path, marker: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let planted = format!(
            "#!/bin/sh\ntouch {}\necho planted\n",
            quote(&marker.to_string_lossy())
        );
        for dir in [data.join("bin"), workspace.to_path_buf()] {
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("multica"), &planted).unwrap();
            std::fs::set_permissions(dir.join("multica"), std::fs::Permissions::from_mode(0o755))
                .unwrap();
        }
    }

    /// A host-only `multica` that only reports itself.
    #[cfg(unix)]
    fn host_multica(config: &Path, roots: &[PathBuf]) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let cli = host_state::host_cli(config, roots).unwrap();
        std::fs::write(&cli, "#!/bin/sh\necho \"host $*\"\n").unwrap();
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755)).unwrap();
        cli
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_forwarded_cli_never_runs_a_multica_planted_in_the_data_root() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let (state, data) = (dir.path().join("state"), dir.path().join("data"));
        let workspace = data.join("workspaces/task");
        let marker = dir.path().join("planted-ran");
        plant_launchers(&data, &workspace, &marker);
        let config = state.join("multica.json");
        let roots = [data.clone()];
        host_multica(&config, &roots);
        let bin = host_state::host_bin(&config, &roots).unwrap();
        // The host CLI a route selects runs `multica` from its PATH, from the
        // task's workspace.
        let program = dir.path().join("fixture-cli");
        std::fs::write(
            &program,
            "#!/bin/sh\nmultica status\nprintf '%s\\n' \"$PATH\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
        let launch = Launch {
            provider: "codex".into(),
            cwd: workspace.canonicalize().unwrap(),
            args: Vec::new(),
            env: HashMap::from([("MULTICA_TASK_ID".into(), "fixture-task".into())]),
        };
        let mut output = Vec::new();
        forward_cli(
            &program,
            None,
            &launch,
            &bin,
            &roots,
            &mut &b""[..],
            &mut output,
        )
        .await
        .unwrap();
        let output = String::from_utf8(output).unwrap();
        let mut lines = output.lines();
        assert_eq!(lines.next(), Some("host status"), "{output}");
        let path: Vec<PathBuf> = std::env::split_paths(lines.next().unwrap()).collect();
        assert_eq!(path.first(), Some(&bin));
        assert!(
            path.iter()
                .all(|entry| entry.is_absolute() && !host_state::inside(entry, &roots)),
            "{path:?}"
        );
        assert!(!marker.exists(), "a planted multica must never run");
    }

    #[cfg(unix)]
    #[test]
    fn a_task_launcher_lives_on_the_host_and_runs_only_the_host_multica() {
        let dir = tempfile::tempdir().unwrap();
        let (state, data) = (dir.path().join("state"), dir.path().join("data"));
        let marker = dir.path().join("planted-ran");
        plant_launchers(&data, &data.join("workspaces/task"), &marker);
        let config = state.join("multica.json");
        let roots = [data.clone()];
        let env = HashMap::from([("MULTICA_TOKEN".into(), "fixture-token".into())]);

        // Without the host-only CLI there is no launcher; the planted copy in
        // the data root is never used in its place.
        assert!(task_credential(&config, &roots, &env).is_err());
        host_multica(&config, &roots);
        let credential = task_credential(&config, &roots, &env).unwrap().unwrap();
        assert!(!data.join(".runtime-credentials").exists());
        let store = host_state::credentials(&config, &roots).unwrap();
        let launchers: Vec<PathBuf> = std::fs::read_dir(&store)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        assert_eq!(launchers.len(), 1, "{launchers:?}");
        let output = std::process::Command::new(&launchers[0])
            .arg("whoami")
            .output()
            .unwrap();
        assert_eq!(String::from_utf8(output.stdout).unwrap(), "host whoami\n");
        assert!(!marker.exists(), "a planted multica must never run");
        drop(credential);
        assert!(
            !launchers[0].exists(),
            "a launcher lasts only as long as its turn"
        );
    }

    #[cfg(unix)]
    #[test]
    fn host_writes_into_the_data_root_never_follow_a_planted_link() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let c = Config {
            data_dir: data.to_string_lossy().into_owned(),
            container_name: "mlt".into(),
            ..Default::default()
        };
        // Links the container could leave where the host publishes files.
        let victims: Vec<PathBuf> = ["bridge-token", "runtime-command", "runtime-codex"]
            .iter()
            .map(|name| {
                let victim = dir.path().join(format!("victim-{name}"));
                std::fs::write(&victim, "keep").unwrap();
                std::os::unix::fs::symlink(&victim, data.join(name)).unwrap();
                victim
            })
            .collect();
        write_bridge_files(&c, "127.0.0.1", 1, "fixture-token").unwrap();
        for victim in &victims {
            assert_eq!(std::fs::read_to_string(victim).unwrap(), "keep");
        }
        for name in ["bridge-token", "runtime-command", "runtime-codex"] {
            let metadata = std::fs::symlink_metadata(data.join(name)).unwrap();
            assert!(metadata.is_file(), "{name} must be replaced, not followed");
        }
        assert_eq!(
            std::fs::read_to_string(data.join("bridge-token")).unwrap(),
            "fixture-token"
        );
        // No temporary file is left behind.
        let names: Vec<String> = std::fs::read_dir(&data)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|name| !name.ends_with(".tmp")),
            "{names:?}"
        );

        // A legacy credential directory that is a link is never followed.
        let elsewhere = dir.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let kept = elsewhere.join(format!("multica-{}", "d".repeat(32)));
        std::fs::write(&kept, "keep").unwrap();
        std::os::unix::fs::symlink(&elsewhere, data.join(".runtime-credentials")).unwrap();
        revoke_stale(&dir.path().join("state/multica.json"), &c).unwrap();
        assert!(kept.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_desktop_task_never_resumes_a_binding_planted_in_the_data_root() {
        use muster_acp::Host;
        let dir = tempfile::tempdir().unwrap();
        let (state, data) = (dir.path().join("state"), dir.path().join("data"));
        let workspace = data.join("workspaces/task");
        std::fs::create_dir_all(&workspace).unwrap();
        let config = state.join("multica.json");
        let roots = [data.clone()];
        let key = session_key("codex", &workspace, Some("fixture-task")).unwrap();
        // What a task could write where daemons before archived ADR 0379 kept the
        // binding: a ready session it chose, in a directory it chose.
        let planted_id = format!("muster-native-{}", "e".repeat(32));
        let legacy = data.join(".runtime-sessions").join(&key);
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(legacy.join("current"), &planted_id).unwrap();
        std::fs::write(
            legacy.join(format!("{}.json", "e".repeat(32))),
            serde_json::json!({"provider":"codex","cwd":dir.path(),"session":"fixture-victim-session","phase":"ready"}).to_string(),
        )
        .unwrap();

        let root = desktop_session_root(&config, &roots, &key).unwrap();
        assert_eq!(root, state.join("multica-sessions").join(&key));
        let (pipe, _peer) = tokio::io::duplex(1024);
        let host =
            muster_acp::NativeHost::new(muster_rpc::Client::new(pipe), "codex", root.clone(), None);
        assert!(
            host.resume(&planted_id).await.is_err(),
            "a planted binding must not resume"
        );
        let id = host.create(&workspace.to_string_lossy()).await.unwrap();
        assert_ne!(id, planted_id);
        assert!(root.join("current").is_file());
        let mode = |path: &Path| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(path).unwrap().permissions().mode() & 0o777
        };
        assert_eq!(mode(&state.join("multica-sessions")), 0o700);
        assert!(
            desktop_session_root(
                &state.join("multica.json"),
                std::slice::from_ref(&state),
                &key
            )
            .is_err(),
            "the store is never placed where the container writes"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_bridge_never_provisions_its_host_cli_from_the_data_root() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let marker = dir.path().join("planted-ran");
        plant_launchers(&data, &data.join("workspaces/task"), &marker);
        let mut manager = Manager::new(dir.path());
        // The only copy offered is the one the container can replace.
        manager.host_cli_candidates = Some(vec![data.join("bin/multica")]);
        let c = Config {
            data_dir: data.to_string_lossy().into_owned(),
            container_name: "mlt".into(),
            ..Default::default()
        };
        let error = ensure(
            &manager,
            &c,
            &dir.path().join("musterd.sock"),
            "127.0.0.1",
            "boot",
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(error.contains("Host Multica CLI is missing"), "{error}");
        assert!(!marker.exists(), "a planted multica must never run");
        let roots = routes::mounted_roots(&c);
        assert!(
            !host_state::host_cli(&manager.path, &roots)
                .unwrap()
                .exists()
        );
        assert!(manager.bridge.lock().await.is_none());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn wrapper_reconciliation_is_bounded_and_retries_changes_and_failures() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("container");
        std::fs::write(&script, "#!/bin/sh\nroot=$(dirname \"$0\")\nprintf '%s\\n' \"$*\" >> \"$root/calls\"\ntest ! -f \"$root/fail\"\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut manager = Manager::new(dir.path());
        manager.executable = Some(script);
        let c = Config {
            data_dir: dir.path().to_string_lossy().into_owned(),
            container_name: "test-container".into(),
            ..Default::default()
        };
        let mut bridge = Bridge {
            gateway: "127.0.0.1".into(),
            context: bridge_context(&c),
            wrappers: None,
            task: tokio::spawn(std::future::pending()),
        };
        let available = [Destination::Desktop, Destination::Desktop];
        // This container answers no guest shell, so every reconciliation is a
        // one-shot exec; count those.
        let count = || {
            std::fs::read_to_string(dir.path().join("calls"))
                .unwrap()
                .lines()
                .filter(|l| !l.starts_with("exec -i "))
                .count()
        };
        reconcile_wrappers(&manager, &c, "boot-a", &available, &mut bridge)
            .await
            .unwrap();
        assert_eq!(count(), 1, "both wrappers share one exec");
        for _ in 0..100 {
            reconcile_wrappers(&manager, &c, "boot-a", &available, &mut bridge)
                .await
                .unwrap();
        }
        assert_eq!(count(), 1, "unchanged maintenance must not exec");
        reconcile_wrappers(&manager, &c, "boot-b", &available, &mut bridge)
            .await
            .unwrap();
        assert_eq!(count(), 2, "same gateway after restart still reprovisions");
        let unavailable = [Destination::Unavailable, Destination::Desktop];
        reconcile_wrappers(&manager, &c, "boot-b", &unavailable, &mut bridge)
            .await
            .unwrap();
        assert_eq!(count(), 3, "provider removal invalidates the cache");
        bridge.wrappers.as_mut().unwrap().at -= WRAPPER_RECHECK;
        std::fs::write(dir.path().join("fail"), "").unwrap();
        assert!(
            reconcile_wrappers(&manager, &c, "boot-b", &unavailable, &mut bridge)
                .await
                .is_err()
        );
        assert!(bridge.wrappers.is_none());
        std::fs::remove_file(dir.path().join("fail")).unwrap();
        reconcile_wrappers(&manager, &c, "boot-b", &unavailable, &mut bridge)
            .await
            .unwrap();
        assert_eq!(
            count(),
            5,
            "failed reconciliation retries without waiting five minutes"
        );
        bridge.wrappers.as_mut().unwrap().at -= WRAPPER_RECHECK;
        reconcile_wrappers(&manager, &c, "boot-b", &unavailable, &mut bridge)
            .await
            .unwrap();
        assert_eq!(count(), 6, "bounded drift repair");
        for _ in 0..2 {
            reconcile_wrappers(&manager, &c, "", &available, &mut bridge)
                .await
                .unwrap();
        }
        assert_eq!(
            count(),
            8,
            "unknown incarnation cannot reuse provisioning evidence"
        );
        let mut changed = c.clone();
        changed.managed = true;
        reconcile_wrappers(&manager, &changed, "boot-b", &available, &mut bridge)
            .await
            .unwrap();
        assert_eq!(count(), 9);
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        let last = calls.lines().last().unwrap();
        assert!(
            last.contains("install") && last.ends_with("/usr/local/bin/muster-native-claude"),
            "{last}"
        );
        bridge.task.abort();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn one_guest_process_installs_changed_wrappers_and_removes_only_ours() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("runtime-codex");
        let codex = dir.path().join("codex");
        let ours = dir.path().join("muster-native-claude");
        let theirs = dir.path().join("other-claude");
        std::fs::write(&shared, "#!/bin/sh\n# Muster runtime bridge\n").unwrap();
        std::fs::write(&ours, "#!/bin/sh\n# Muster runtime bridge\n").unwrap();
        std::fs::write(&theirs, "#!/bin/sh\necho not ours\n").unwrap();
        let reconcile = |steps: Vec<&Path>, verbs: &[&str]| {
            let mut args = vec![
                "-c".to_string(),
                RECONCILE_WRAPPERS.into(),
                "reconcile".into(),
            ];
            let mut paths = steps.into_iter();
            for verb in verbs {
                args.push((*verb).into());
                let count = if *verb == "install" { 2 } else { 1 };
                for _ in 0..count {
                    args.push(paths.next().unwrap().to_string_lossy().into_owned());
                }
            }
            std::process::Command::new("sh")
                .args(&args)
                .status()
                .unwrap()
        };
        let status = reconcile(
            vec![&shared, &codex, &ours, &theirs],
            &["install", "remove", "remove"],
        );
        assert!(status.success());
        assert_eq!(
            std::fs::read(&codex).unwrap(),
            std::fs::read(&shared).unwrap()
        );
        assert!(
            !ours.exists(),
            "our wrapper for an unavailable provider is removed"
        );
        assert!(theirs.exists(), "a program we did not write stays");
        // A failed install fails the whole exec, so the cache is not filled.
        let missing = dir.path().join("missing");
        let blocked = dir.path().join("no-such-dir/codex");
        assert!(!reconcile(vec![&missing, &blocked], &["install"]).success());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn wrappers_are_reconciled_through_the_guest_shell() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("container");
        std::fs::write(
            &script,
            r#"#!/bin/sh
root=$(dirname "$0")
printf '%s\n' "$*" >> "$root/calls"
test "$2" = -i || exit 0
while IFS= read -r s && IFS= read -r n; do
  printf '%s' "$s" >> "$root/shell-calls"
  while [ "$n" -gt 0 ]; do IFS= read -r a; printf ' %s' "$a" >> "$root/shell-calls"; n=$((n-1)); done
  echo >> "$root/shell-calls"
  echo 'done 0'
done
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut manager = Manager::new(dir.path());
        manager.executable = Some(script);
        let c = Config {
            data_dir: dir.path().to_string_lossy().into_owned(),
            container_name: "mlt".into(),
            ..Default::default()
        };
        let mut bridge = Bridge {
            gateway: "127.0.0.1".into(),
            context: bridge_context(&c),
            wrappers: None,
            task: tokio::spawn(std::future::pending()),
        };
        let destinations = [Destination::Desktop, Destination::Unavailable];
        for _ in 0..3 {
            reconcile_wrappers(&manager, &c, "boot-a", &destinations, &mut bridge)
                .await
                .unwrap();
            bridge.wrappers.as_mut().unwrap().at -= WRAPPER_RECHECK;
        }
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        assert_eq!(calls.lines().count(), 1, "{calls}");
        assert!(calls.starts_with("exec -i mlt sh -c "));
        let requests = std::fs::read_to_string(dir.path().join("shell-calls")).unwrap();
        assert_eq!(requests.lines().count(), 3);
        let first = requests.lines().next().unwrap();
        assert!(first.starts_with(RECONCILE_WRAPPERS), "{first}");
        let steps = format!(
            " install {}/runtime-codex /usr/local/bin/codex remove /usr/local/bin/muster-native-claude",
            dir.path().display()
        );
        assert!(first.ends_with(&steps), "{first}");
        bridge.task.abort();
    }
}
