//! Local-owner Apple container lifecycle; credentials never cross the app ABI.
use crate::Error;
use muster_agent::native_runtime;
use muster_proto::v1;
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
// The bridge serves tasks and an image is mounted on Unix only. Elsewhere
// nothing calls these rules but their tests.
#[cfg_attr(not(unix), allow(dead_code))]
mod bridge;
mod browse;
mod guest_shell;
mod host_state;
#[cfg_attr(not(unix), allow(dead_code))]
mod image;
mod installation;
pub(crate) mod operations;
pub(crate) mod ownership;
mod routes;
pub(crate) mod service;
mod task_session;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Config {
    data_dir: String,
    installer_url: String,
    server_url: String,
    app_url: String,
    keep_alive: bool,
    container_name: String,
    managed: bool,
    runtime_bridge: bool,
    installed: bool,
    // Stable shared path retained after a physical data-directory migration.
    mount_dir: String,
    // Per-provider runtime routes (ADR 0014), changed only by the ROUTE
    // action. A missing provider is `auto`. Daemons before archived ADR 0374 ignore
    // this field and keep the automatic route.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    routes: std::collections::BTreeMap<String, RouteConfig>,
}
/// One stored route. The kind stays text so a name from a newer daemon is
/// read back as unknown (and refused) instead of making the file unreadable.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct RouteConfig {
    kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    gateway_version: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    custom_path: String,
}
impl Config {
    /// The stored route for `provider`; `None` when its kind is unknown to
    /// this daemon, which takes no new task rather than guessing.
    fn route(&self, provider: &str) -> Option<native_runtime::Route> {
        let Some(saved) = self.routes.get(provider) else {
            return Some(native_runtime::Route::default());
        };
        Some(native_runtime::Route {
            kind: native_runtime::RouteKind::parse(&saved.kind)?,
            gateway_version: saved.gateway_version.clone(),
            custom_path: PathBuf::from(&saved.custom_path),
        })
    }
    fn set_route(&mut self, provider: &str, route: &native_runtime::Route) {
        if route.kind == native_runtime::RouteKind::Auto {
            self.routes.remove(provider);
            return;
        }
        self.routes.insert(
            provider.into(),
            RouteConfig {
                kind: route.kind.name().into(),
                gateway_version: route.gateway_version.clone(),
                custom_path: route.custom_path.to_string_lossy().into_owned(),
            },
        );
    }
}
/// Read a stored configuration; a missing file is the default one.
fn read_config(path: &Path) -> Result<Config, Error> {
    match std::fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|_| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::MULTICA_CONFIGURATION_UNREADABLE
            ))
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Config {
            data_dir: default_root(),
            container_name: "muster-multica".into(),
            ..Default::default()
        }),
        Err(e) => Err(io(e)),
    }
}
pub struct Manager {
    pub(crate) issuer: std::sync::OnceLock<crate::llm::managed::Issuer>,
    installation: installation::Installation,
    path: PathBuf,
    executable: Option<PathBuf>,
    gate: tokio::sync::Mutex<()>,
    browse_gate: tokio::sync::Semaphore,
    app_session_gate: std::sync::Arc<tokio::sync::Mutex<()>>,
    bridge: tokio::sync::Mutex<Option<bridge::Bridge>>,
    daemon_seen: std::sync::Mutex<Option<DaemonSeen>>,
    guest_shell: tokio::sync::Mutex<guest_shell::State>,
    last_error: std::sync::Mutex<String>,
    // Tests supply the host Multica CLI so installation can be exercised
    // without touching an operator's ~/.local/bin.
    #[cfg(test)]
    host_cli_candidates: Option<Vec<PathBuf>>,
    // Tests supply hdiutil and mount_apfs stand-ins for the data-image mount.
    #[cfg(test)]
    disk_tools: Option<PathBuf>,
}
/// Every `container exec` leaves about 75 KB in Apple's per-container runtime
/// helper until the container stops (ADR 0014). Without a guest shell, a daemon
/// seen running is probed again only after this long or a container restart,
/// and a guest shell that failed is not reopened sooner.
const DAEMON_RECHECK: Duration = Duration::from_secs(300);
/// Whether the guest Multica daemon runs. Multica 0.3.57 can run its daemon
/// without writing /root/.multica/daemon.pid, so the pid file is only one
/// signal. Fall back to the guest process table and match the executable name,
/// not this probe's own shell command line. One line, so the guest shell can
/// carry it.
const DAEMON_PROBE: &str = r#"p=$(cat /root/.multica/daemon.pid 2>/dev/null) || true; case $p in ''|*[!0-9]*) ;; *) tr '\0' ' ' < /proc/$p/cmdline 2>/dev/null | grep -q 'multica.*daemon' && exit 0 ;; esac; for d in /proc/[0-9]*; do case "$(readlink $d/exe 2>/dev/null)" in */multica) exit 0 ;; esac; done; exit 1"#;
/// The last exec probe that found the guest Multica daemon running.
struct DaemonSeen {
    container: String,
    incarnation: String,
    at: std::time::Instant,
}
/// The container's start time, which changes with every restart.
fn incarnation(row: &serde_json::Value) -> &str {
    row["status"]["startedDate"].as_str().unwrap_or_default()
}
impl Drop for Manager {
    fn drop(&mut self) {
        if let Some(bridge) = self.bridge.get_mut().take() {
            bridge.task.abort();
        }
    }
}
impl Manager {
    pub(crate) fn retired_counts(&self) -> (u32, u32) {
        let routes = self
            .load()
            .map(|c| c.routes.values().filter(|r| r.kind == "catboss").count() as u32)
            .unwrap_or_default();
        (routes, bridge::retired_pins(&self.path))
    }
    async fn gateways(&self, provider: &str) -> Vec<v1::GatewayOption> {
        let Some(d) = self.issuer.get().and_then(|i| i.0.upgrade()) else {
            return Vec::new();
        };
        crate::llm::managed::options(&d, provider, "multica")
            .await
            .map(|o| o.choices)
            .unwrap_or_default()
    }
    pub fn new(root: &Path) -> Self {
        Self {
            issuer: Default::default(),
            installation: Default::default(),
            path: root.join("multica.json"),
            executable: None,
            gate: tokio::sync::Mutex::new(()),
            app_session_gate: Default::default(),
            browse_gate: tokio::sync::Semaphore::new(2),
            bridge: tokio::sync::Mutex::new(None),
            daemon_seen: std::sync::Mutex::new(None),
            guest_shell: Default::default(),
            last_error: std::sync::Mutex::new(String::new()),
            #[cfg(test)]
            host_cli_candidates: None,
            #[cfg(test)]
            disk_tools: None,
        }
    }
    async fn command(&self, args: &[&str], seconds: u64) -> Result<Vec<u8>, Error> {
        let executable = self.executable.clone().map(Ok).unwrap_or_else(binary)?;
        run(&executable, args, seconds).await
    }
    async fn install_command(&self, args: &[&str], seconds: u64) -> Result<(), Error> {
        let executable = self.executable.clone().map(Ok).unwrap_or_else(binary)?;
        self.installation
            .run(tokio::process::Command::new(executable).args(args), seconds)
            .await
    }
    fn load(&self) -> Result<Config, Error> {
        read_config(&self.path)
    }
    fn save(&self, config: &Config) -> Result<(), Error> {
        let bytes = serde_json::to_vec(config).map_err(|e| Error::Invalid(e.to_string().into()))?;
        let temp = self.path.with_extension("json.tmp");
        private_write(&temp, &bytes)?;
        std::fs::rename(temp, &self.path).map_err(io)
    }
    /// Store one provider's route after checking it against this host. Only
    /// an installed or adopted configuration takes a route: writing the file
    /// first would change how an existing container is adopted.
    fn set_route(
        &self,
        r: v1::MulticaRoute,
        inventory: impl Fn(&str) -> native_runtime::Inventory,
    ) -> Result<(), Error> {
        if !self.path.is_file() {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::INSTALL_ADOPT_MULTICA_BEFORE_CHOOSING_RUNTIME
            )));
        }
        let kind = v1::multica_route::Kind::try_from(r.kind)
            .ok()
            .map(routes::route_kind)
            .ok_or_else(|| {
                Error::Invalid(muster_agent::display!(daemon_errors::UNKNOWN_RUNTIME_ROUTE))
            })?;
        let route = native_runtime::Route {
            kind,
            gateway_version: r.gateway_version.trim().into(),
            custom_path: PathBuf::from(r.custom_path.trim()),
        };
        let inventory = inventory(&r.provider);
        let route = native_runtime::validate_route(&r.provider, route, &inventory)?;
        let mut c = self.load()?;
        // A program the container can write would never be run; refuse it
        // rather than store a route that takes no task.
        if route.kind != native_runtime::RouteKind::Auto
            && routes::resolve(&route, &inventory, &routes::mounted_roots(&c))?
                == native_runtime::Destination::Unavailable
        {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::SELECTED_RUNTIME_INSIDE_DIRECTORY_MULTICA_CONTAI
            )));
        }
        c.set_route(&r.provider, &route);
        self.save(&c)
    }
    /// The saved configuration resolved against the container inventory and
    /// the guest's Multica URLs, for status and Settings.
    async fn observed(&self, c: Config) -> Result<(Config, Option<serde_json::Value>), Error> {
        let (mut c, row) = self.listed(c).await?;
        if row
            .as_ref()
            .is_some_and(|r| r["status"]["state"] == "running")
            && (c.app_url.is_empty() || c.server_url.is_empty())
            && let Ok(output) = self
                .command(
                    &[
                        "exec",
                        &c.container_name,
                        "multica",
                        "config",
                        "get",
                        "app_url",
                    ],
                    5,
                )
                .await
        {
            let text = String::from_utf8_lossy(&output);
            for line in text.lines() {
                if let Some(value) = line.trim().strip_prefix("app_url:")
                    && c.app_url.is_empty()
                    && valid_https(value.trim())
                {
                    c.app_url = value.trim().into();
                }
                if let Some(value) = line.trim().strip_prefix("server_url:")
                    && c.server_url.is_empty()
                    && valid_https(value.trim())
                {
                    c.server_url = value.trim().into();
                }
            }
        }
        Ok((c, row))
    }
    /// The container inventory alone. Supervision reads only this every pass:
    /// `container list` costs Apple's runtime helper nothing, an exec does
    /// (ADR 0014).
    async fn listed(&self, mut c: Config) -> Result<(Config, Option<serde_json::Value>), Error> {
        let list = self
            .command(&["list", "--all", "--format", "json"], 10)
            .await?;
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&list).map_err(|_| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::COULD_NOT_DECODE_APPLE_CONTAINER_INVENTORY
            ))
        })?;
        let row = rows
            .iter()
            .find(|r| r["id"].as_str() == Some(c.container_name.as_str()))
            .or_else(|| {
                if !self.path.exists() {
                    rows.iter().find(|r| r["id"] == "mlt")
                } else {
                    None
                }
            })
            .cloned();
        if let Some(row) = &row {
            c.container_name = row["id"].as_str().unwrap_or_default().into();
            if !self.path.exists() {
                if let Some(mount) = row["configuration"]["mounts"]
                    .as_array()
                    .and_then(|m| m.iter().find(|m| m["source"] == m["destination"]))
                {
                    c.data_dir = mount["source"].as_str().unwrap_or(&c.data_dir).to_owned();
                    c.mount_dir = c.data_dir.clone();
                }
            }
        }
        Ok((c, row))
    }
    pub async fn request(
        &self,
        r: v1::MulticaRequest,
        socket: &Path,
    ) -> Result<v1::MulticaStatus, Error> {
        if !cfg!(target_os = "macos") {
            return Ok(v1::MulticaStatus::default());
        }
        let action = v1::multica_request::Action::try_from(r.action).map_err(|_| {
            Error::Invalid(muster_agent::display!(
                daemon_errors::UNKNOWN_MULTICA_ACTION
            ))
        })?;
        if action == v1::multica_request::Action::Progress {
            return Ok(v1::MulticaStatus {
                installation: Some(self.installation.snapshot()),
                ..Default::default()
            });
        }
        // CHECK may recover an in-flight installation without waiting on its gate.
        if action == v1::multica_request::Action::Check {
            return self.status().await;
        }
        let _guard = self.gate.try_lock().map_err(|_| {
            Error::Busy(muster_agent::display!(
                daemon_errors::MULTICA_SETUP_ALREADY_RUNNING
            ))
        })?;
        if action == v1::multica_request::Action::Route {
            // Boxed so a second reconciliation future does not enlarge the
            // RPC dispatch future, which already runs close to its stack.
            return Box::pin(self.route(r.route.unwrap_or_default(), socket)).await;
        }
        let installing = action == v1::multica_request::Action::Install;
        let _attempt = installing.then(|| self.installation.begin());
        let mut result = self.request_inner(r, socket, action).await;
        if installing {
            let error = match &result {
                Err(error) => Some(error.to_string()),
                Ok(_) => {
                    let error = self.last_error.lock().unwrap().clone();
                    (!error.is_empty()).then_some(error)
                }
            };
            self.installation.finish(error.as_deref());
            // Even validation failures return their completed diagnostics to the UI.
            if result.is_err() {
                result = self.status().await;
            }
            if let Ok(status) = &mut result {
                status.installation = Some(self.installation.snapshot());
                status.busy = false;
                if let Some(error) = error {
                    status.message = error;
                }
            }
        }
        result
    }
    /// ROUTE: store one provider's route, then apply it to a running
    /// container's wrappers. Never starts a container, daemon or task.
    async fn route(
        &self,
        route: v1::MulticaRoute,
        socket: &Path,
    ) -> Result<v1::MulticaStatus, Error> {
        if route.kind() == v1::multica_route::Kind::MusterGateway
            && !self
                .gateways(&route.provider)
                .await
                .iter()
                .any(|o| o.version == route.gateway_version)
        {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::GATEWAY_SETTINGS
            )));
        }
        self.set_route(route, routes::inventory)?;
        let c = self.load()?;
        if c.keep_alive || c.runtime_bridge {
            *self.last_error.lock().unwrap() = self
                .reconcile_runtime(&c, socket)
                .await
                .err()
                .map(|e| e.to_string())
                .unwrap_or_default();
        }
        self.status().await
    }
    async fn request_inner(
        &self,
        r: v1::MulticaRequest,
        socket: &Path,
        action: v1::multica_request::Action,
    ) -> Result<v1::MulticaStatus, Error> {
        *self.last_error.lock().unwrap() = String::new();
        if action != v1::multica_request::Action::Check {
            // A settings change or install probes the daemon again at once.
            *self.daemon_seen.lock().unwrap() = None;
            let current = self.load()?;
            // Install/opt-in may start Apple's runtime. A read-only CHECK never does.
            let (old, row) = match self.observed(current.clone()).await {
                Ok(observed) => observed,
                Err(error) if action == v1::multica_request::Action::Install || r.keep_alive => {
                    self.command(&["system", "start"], 60)
                        .await
                        .map_err(|_| error)?;
                    self.observed(current).await?
                }
                Err(error) => return Err(error),
            };
            let mut c = validate(r, &old)?;
            if action == v1::multica_request::Action::Install {
                c.runtime_bridge = true;
            }
            if row.is_some() && c.container_name != old.container_name {
                return Err(Error::Invalid(muster_agent::display!(
                    daemon_errors::KEEP_INSTALLED_CONTAINER_NAME
                )));
            }
            if let Some(row) = row.as_ref()
                && c.data_dir != old.data_dir
            {
                if row["status"]["state"] == "running" {
                    return Err(Error::Conflict(muster_agent::display!(
                        daemon_errors::TURN_OFF_KEEP_ALIVE_STOP_CONTAINER
                    )));
                }
                accept_migrated_root(&old, &c, row)?;
                c.mount_dir = c.data_dir.clone();
            }
            if action == v1::multica_request::Action::Install
                && (row.is_none() || (c.managed && !c.installed))
            {
                if c.installer_url.is_empty() {
                    return Err(Error::Invalid(muster_agent::display!(
                        daemon_errors::ENTER_TRUSTED_HTTPS_MULTICA_INSTALLER_URL
                    )));
                }
                c.managed = true;
                c.mount_dir = c.data_dir.clone();
                self.save(&c)?;
                if let Err(error) = install(self, &c, row.is_none()).await {
                    *self.last_error.lock().unwrap() = error.to_string();
                    return self.status().await;
                }
                c.installed = true;
                self.save(&c)?;
            } else {
                if row
                    .as_ref()
                    .is_some_and(|r| r["status"]["state"] == "running")
                {
                    c.installed = self
                        .command(
                            &[
                                "exec",
                                &c.container_name,
                                "test",
                                "-x",
                                "/usr/local/bin/multica",
                            ],
                            5,
                        )
                        .await
                        .is_ok();
                    if !c.managed && c.keep_alive && daemon_running(self, &c).await {
                        // Keep the legacy bridge environment inside its own container.
                        self.command(&["exec", &c.container_name, "sh", "-c",
                            "umask 077; p=$(cat /root/.multica/daemon.pid); case $p in ''|*[!0-9]*) exit 1;; esac; awk 'BEGIN{RS=\"\\0\";ORS=\"\\0\"} /^(MUSTER_BRIDGE_(TOKEN|HOST|PORT|VERSION)|MULTICA_WORKSPACES_ROOT)=/' /proc/$p/environ > /root/.multica/muster-environment"], 5).await?;
                    }
                }
                self.save(&c)?;
                if row
                    .as_ref()
                    .is_some_and(|r| r["status"]["state"] == "running")
                {
                    for (key, value) in [("server_url", &c.server_url), ("app_url", &c.app_url)] {
                        if !value.is_empty() {
                            self.command(
                                &[
                                    "exec",
                                    &c.container_name,
                                    "multica",
                                    "config",
                                    "set",
                                    key,
                                    value,
                                ],
                                15,
                            )
                            .await?;
                        }
                    }
                }
            }
            if action == v1::multica_request::Action::Install && !c.managed {
                self.installation.stage(muster_agent::display!(
                    multica_daemon::STAGE_CHECKING_DEPENDENCIES
                ));
                self.install_command(&["exec", &c.container_name, "sh", "-c",
                    "set -eu; command -v git >/dev/null && command -v ssh >/dev/null && command -v socat >/dev/null || { apt-get update -qq; DEBIAN_FRONTEND=noninteractive apt-get install -y -qq git openssh-client socat; }"], 300).await?;
            }
            if action == v1::multica_request::Action::Install
                && !host_state::host_cli(&self.path, &routes::mounted_roots(&c))?.is_file()
            {
                install_host(self, &c).await?;
            }
            if action == v1::multica_request::Action::Install {
                self.installation.stage(muster_agent::display!(
                    multica_daemon::STAGE_CHECKING_SERVICE
                ));
            }
            *self.last_error.lock().unwrap() = if c.keep_alive {
                self.ensure(&c, socket)
                    .await
                    .err()
                    .map(|e| e.to_string())
                    .unwrap_or_default()
            } else {
                String::new()
            };
        }
        self.status().await
    }
    async fn status(&self) -> Result<v1::MulticaStatus, Error> {
        let mut c = self.load()?;
        let (row, inventory_error) = match self.observed(c.clone()).await {
            Ok((found, row)) => {
                c = found;
                (row, None)
            }
            Err(e) => (None, Some(e.to_string())),
        };
        let running = row
            .as_ref()
            .is_some_and(|r| r["status"]["state"] == "running");
        let current = row.as_ref().map(incarnation).unwrap_or_default();
        let installed = if running {
            const INSTALLED: &str = "test -x /usr/local/bin/multica";
            match self.shell(&c, current, INSTALLED, &[], 5).await {
                Some(test) => test.is_ok(),
                None => self
                    .command(&["exec", &c.container_name, "sh", "-c", INSTALLED], 5)
                    .await
                    .is_ok(),
            }
        } else {
            row.is_some() && c.installed
        };
        let installed = installed && (!c.managed || c.installed);
        let daemon = running
            && installed
            && match self.shell(&c, current, DAEMON_PROBE, &[], 5).await {
                Some(probe) => probe.is_ok(),
                None => daemon_running(self, &c).await,
            };
        if running && installed {
            // Status always probes; its answer refreshes supervision's evidence.
            self.note_daemon(&c, current, daemon);
        }
        // A saved root whose installed container still mounts another path needs
        // the attended offline migration before Settings may accept it.
        let migration_required =
            self.path.is_file() && row.as_ref().is_some_and(|r| !mounts_match(&c, r));
        let version = if installed && running {
            self.guest_version(&c).await
        } else {
            String::new()
        };
        let message = inventory_error.unwrap_or_else(|| {
            let error = self.last_error.lock().unwrap().clone();
            if !error.is_empty() {
                return error;
            }
            if daemon {
                "Multica daemon is running"
            } else if installed {
                "Installed; start the container and log in to Multica"
            } else if row.is_some() {
                "Container exists; installation is incomplete"
            } else {
                "Install Multica in an Apple container"
            }
            .into()
        });
        let executable = binary().unwrap_or_else(|_| PathBuf::from("container"));
        let login_command = format!(
            "{} exec -it {} multica login",
            quote(&executable.to_string_lossy()),
            quote(&c.container_name)
        );
        let progress = self.installation.snapshot();
        // Routes are offered only where ROUTE can store one: an adopted
        // container without a saved configuration gets none.
        let routes = if self.path.is_file() {
            let mut routes = routes::statuses(&c);
            for status in &mut routes {
                status.gateways = self.gateways(&status.provider).await;
                if let Some(route) = &status.route
                    && route.kind() == v1::multica_route::Kind::MusterGateway
                    && !status
                        .gateways
                        .iter()
                        .any(|o| o.version == route.gateway_version)
                {
                    (status.message, status.message_text) =
                        muster_agent::display!(daemon_errors::GATEWAY_SETTINGS).split();
                    (status.effective, status.effective_text) =
                        muster_agent::display!(multica_daemon::ROUTE_UNAVAILABLE).split();
                }
            }
            routes
        } else {
            Vec::new()
        };
        Ok(v1::MulticaStatus {
            routes,
            supported: true,
            installed,
            running: daemon,
            data_dir: c.data_dir,
            installer_url: c.installer_url,
            server_url: c.server_url,
            app_url: c.app_url,
            keep_alive: c.keep_alive,
            container_name: c.container_name,
            message,
            login_command,
            busy: progress.busy,
            installation: (progress.busy || progress.finished).then_some(progress),
            migration_required,
            version,
            message_text: None,
        })
    }
    /// Remove task-scoped launchers left by a previous bridge process. The bridge
    /// listener does not exist yet at daemon startup, so no active turn owns them.
    pub async fn startup(&self) {
        if !cfg!(target_os = "macos") {
            return;
        }
        let Ok(c) = self.load() else { return };
        if c.data_dir.is_empty() || (!c.keep_alive && !c.runtime_bridge) {
            return;
        }
        if let Err(error) = bridge::revoke_stale(&self.path, &c) {
            log::warn!("Multica task credential cleanup failed: {error}");
        }
    }
    /// Whether an exec probe found the daemon running in this incarnation of
    /// the container within [`DAEMON_RECHECK`]. An unknown incarnation never
    /// reuses evidence, so a restart cannot hide behind it.
    fn daemon_seen_recently(&self, c: &Config, incarnation: &str) -> bool {
        !incarnation.is_empty()
            && self
                .daemon_seen
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|seen| {
                    seen.container == c.container_name
                        && seen.incarnation == incarnation
                        && seen.at.elapsed() < DAEMON_RECHECK
                })
    }
    /// Record a probe result: only a running daemon in a known incarnation is
    /// remembered; anything else forgets earlier evidence.
    fn note_daemon(&self, c: &Config, incarnation: &str, running: bool) {
        *self.daemon_seen.lock().unwrap() =
            (running && !incarnation.is_empty()).then(|| DaemonSeen {
                container: c.container_name.clone(),
                incarnation: incarnation.into(),
                at: std::time::Instant::now(),
            });
    }
    async fn guest_version(&self, c: &Config) -> String {
        self.command(&["exec", &c.container_name, "multica", "--version"], 5)
            .await
            .ok()
            .map(|bytes| version_text(&bytes))
            .unwrap_or_default()
    }
    pub async fn maintain(&self, socket: &Path) {
        let Ok(_guard) = self.gate.try_lock() else {
            return;
        };
        let result = async {
            let c = self.load()?;
            if !c.keep_alive && !c.runtime_bridge {
                return Ok(());
            }
            if c.keep_alive {
                return self.ensure(&c, socket).await;
            }
            // Opted into the runtime bridge but not supervision: reconcile only an
            // already running container, never start one, its daemon or a task.
            self.reconcile_runtime(&c, socket).await
        }
        .await;
        *self.last_error.lock().unwrap() = result
            .err()
            .map(|e: Error| e.to_string())
            .unwrap_or_default();
    }
    async fn reconcile_runtime(&self, c: &Config, socket: &Path) -> Result<(), Error> {
        let (_, row) = self.listed(c.clone()).await?;
        let Some(row) = row else { return Ok(()) };
        if row["status"]["state"] != "running" {
            return Ok(());
        }
        self.ensure_bridge(c, socket, &row).await
    }
    async fn ensure_bridge(
        &self,
        c: &Config,
        socket: &Path,
        row: &serde_json::Value,
    ) -> Result<(), Error> {
        if !(c.managed || c.runtime_bridge) {
            return Ok(());
        }
        let gateway = row["status"]["networks"]
            .as_array()
            .and_then(|ns| ns.first())
            .and_then(|n| n["ipv4Gateway"].as_str())
            .ok_or_else(|| {
                Error::Unavailable(muster_agent::display!(
                    daemon_errors::CONTAINER_BRIDGE_ADDRESS_UNAVAILABLE
                ))
            })?;
        bridge::ensure(self, c, socket, gateway, incarnation(row)).await
    }
    async fn ensure(&self, c: &Config, socket: &Path) -> Result<(), Error> {
        let (_, row) = match self.listed(c.clone()).await {
            Ok(listed) => listed,
            Err(error) => {
                self.command(&["system", "start"], 60)
                    .await
                    .map_err(|_| error)?;
                self.listed(c.clone()).await?
            }
        };
        let row = row.ok_or_else(|| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::MULTICA_CONTAINER_MISSING_USE_INSTALL
            ))
        })?;
        // A container this pass starts has no daemon evidence yet.
        let started = row["status"]["state"] != "running";
        if started {
            image::prepare(self, c).await?;
            host_state::plain_mount_sources(&shared_roots(c), mount_sources(&row))?;
            self.command(&["start", &c.container_name], 60).await?;
        }
        let mut current = if started { "" } else { incarnation(&row) }.to_owned();
        if c.managed || c.runtime_bridge {
            let (_, row) = self.listed(c.clone()).await?;
            let row = row.ok_or_else(|| {
                Error::Unavailable(muster_agent::display!(
                    daemon_errors::MULTICA_CONTAINER_MISSING_USE_INSTALL
                ))
            })?;
            self.ensure_bridge(c, socket, &row).await?;
            if !started {
                current = incarnation(&row).to_owned();
            }
        }
        // The container state above is read every pass without an exec. The
        // daemon is probed through the guest shell every pass; without one, by
        // a one-shot exec only when the evidence is stale.
        let running = match self.shell(c, &current, DAEMON_PROBE, &[], 5).await {
            Some(probe) => probe.is_ok(),
            None if self.daemon_seen_recently(c, &current) => return Ok(()),
            None => daemon_running(self, c).await,
        };
        // A daemon this pass starts is confirmed by the next pass's probe.
        self.note_daemon(c, &current, running);
        if !running {
            let args = daemon_start_args(c);
            self.command(&args.iter().map(String::as_str).collect::<Vec<_>>(), 30)
                .await?;
        }
        Ok(())
    }
}
fn daemon_start_args(c: &Config) -> Vec<String> {
    let mut args = vec![
        "exec".into(),
        "--env".into(),
        format!("MULTICA_WORKSPACES_ROOT={}", workspaces(c)),
    ];
    if c.managed || c.runtime_bridge {
        args.extend([
            "--env".into(),
            "MULTICA_CODEX_PATH=/usr/local/bin/codex".into(),
            "--env".into(),
            "MULTICA_NATIVE_CLAUDE_PATH=/usr/local/bin/muster-native-claude".into(),
        ]);
    }
    args.extend([c.container_name.clone(), "sh".into(), "-c".into(),
        "if [ -f /root/.multica/muster-environment ]; then xargs -0 sh -c 'exec env \"$@\" multica daemon start' starter < /root/.multica/muster-environment; else exec multica daemon start; fi".into()]);
    args
}
fn default_root() -> String {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("Documents/Multica")
        .to_string_lossy()
        .into_owned()
}
fn io(e: std::io::Error) -> Error {
    Error::Unavailable(e.to_string().into())
}
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
fn binary() -> Result<PathBuf, Error> {
    ["/opt/homebrew/bin/container", "/usr/local/bin/container"]
        .into_iter()
        .map(PathBuf::from)
        .find(|p| p.is_file())
        .ok_or_else(|| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::INSTALL_APPLE_CONTAINER_FIRST_HTTPS_GITHUB
            ))
        })
}
fn valid_https(text: &str) -> bool {
    url::Url::parse(text).is_ok_and(|url| {
        url.scheme() == "https"
            && url.host_str().is_some()
            && url.username().is_empty()
            && url.password().is_none()
    })
}

fn validate(r: v1::MulticaRequest, old: &Config) -> Result<Config, Error> {
    let path = if let Some(tail) = r.data_dir.strip_prefix("~/") {
        PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(tail)
    } else {
        PathBuf::from(&r.data_dir)
    };
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if !path.is_absolute()
        || path.components().count() < 3
        || path.parent().is_none()
        || home
            .as_ref()
            .is_some_and(|h| path == *h || path == h.join("Documents"))
        || path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        || r.data_dir.contains(['\n', '\r', ':', ','])
    {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::CHOOSE_DEDICATED_ABSOLUTE_DATA_DIRECTORY_WITHOUT
        )));
    }
    if !r
        .container_name
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphanumeric)
        || r.container_name.len() > 63
        || !r
            .container_name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::USE_SIMPLE_MULTICA_CONTAINER_NAME
        )));
    }
    for text in [&r.installer_url, &r.server_url, &r.app_url] {
        if text.is_empty() {
            continue;
        }
        let url = url::Url::parse(text).map_err(|_| {
            Error::Invalid(muster_agent::display!(daemon_errors::ENTER_VALID_HTTPS_URL))
        })?;
        if url.scheme() != "https"
            || url.host_str().is_none()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return Err(Error::Invalid(muster_agent::display!(
                daemon_errors::MULTICA_URLS_MUST_USE_HTTPS_WITHOUT
            )));
        }
    }
    Ok(Config {
        data_dir: path.to_string_lossy().into_owned(),
        installer_url: r.installer_url,
        server_url: r.server_url,
        app_url: r.app_url,
        keep_alive: r.keep_alive,
        container_name: r.container_name,
        managed: old.managed,
        runtime_bridge: old.runtime_bridge,
        installed: old.installed,
        mount_dir: old.mount_dir.clone(),
        // Only ROUTE changes routes; a SAVE or INSTALL, including one from a
        // shell that predates them, keeps what is stored.
        routes: old.routes.clone(),
    })
}
// A save adopts a completed offline migration. It never creates a legacy
// symlink or edits Apple's version-specific container metadata.
fn accept_migrated_root(old: &Config, new: &Config, row: &serde_json::Value) -> Result<(), Error> {
    let old_path = Path::new(&old.data_dir);
    let new_path = Path::new(&new.data_dir);
    if !matches!(old_path.symlink_metadata(), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
        || !new_path.is_dir()
        || new_path.is_symlink()
    {
        return Err(Error::Conflict(muster_agent::display!(
            daemon_errors::COMPLETE_OFFLINE_DATA_MIGRATION_REMOVE_OLD
        )));
    }
    let retains_old = row["configuration"]["mounts"]
        .as_array()
        .is_some_and(|mounts| {
            mounts.iter().any(|mount| {
                ["source", "destination"].iter().any(|key| {
                    mount[key]
                        .as_str()
                        .is_some_and(|path| Path::new(path).starts_with(old_path))
                })
            })
        });
    if !mounts_match(new, row) || retains_old {
        return Err(Error::Conflict(muster_agent::display!(
            daemon_errors::UPDATE_STOPPED_CONTAINER_BIND_MOUNTS_NEW
        )));
    }
    Ok(())
}
/// Whether the installed container already serves `c`'s data root. A managed
/// install mounts the root, its config and its workspaces; an adopted container
/// mounts the root at the same path on host and guest.
fn mounts_match(c: &Config, row: &serde_json::Value) -> bool {
    let Some(mounts) = row["configuration"]["mounts"].as_array() else {
        return false;
    };
    let data = Path::new(&c.data_dir);
    let mounted = |source: &Path, destination: &Path| {
        mounts.iter().any(|mount| {
            mount["source"].as_str() == source.to_str()
                && mount["destination"].as_str() == destination.to_str()
        })
    };
    if c.managed {
        mounted(data, Path::new("/muster"))
            && mounted(&data.join("config"), Path::new("/root/.multica"))
            && mounted(&data.join("workspaces"), &data.join("workspaces"))
    } else {
        mounted(data, data)
    }
}
/// The bind-mount sources Apple `container` records for a container.
fn mount_sources(row: &serde_json::Value) -> impl Iterator<Item = &Path> {
    row["configuration"]["mounts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|mount| mount["source"].as_str().map(Path::new))
}
/// The data root and the shared path it is mounted at: the roots below which
/// every bind-mount source must be a plain directory (ADR 0014).
fn shared_roots(c: &Config) -> Vec<PathBuf> {
    [&c.data_dir, &c.mount_dir]
        .into_iter()
        .filter(|root| !root.is_empty())
        .map(PathBuf::from)
        .collect()
}
/// The first line of a guest `multica --version` probe, bounded and printable.
fn version_text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .filter(|ch| !ch.is_control())
        .take(120)
        .collect::<String>()
        .trim()
        .to_owned()
}
/// Replace `path` with a private file holding `bytes`. The container can
/// write the data root and could leave a link where a host write lands, so
/// the bytes go to a new randomly named file, created exclusively (a link
/// there refuses it), which is then renamed over `path`: a rename replaces a
/// link at `path` instead of writing through it (ADR 0014).
fn private_write(path: &Path, bytes: &[u8]) -> Result<(), Error> {
    use std::io::Write;
    let name = path.file_name().ok_or_else(|| {
        Error::Invalid(muster_agent::display!(
            daemon_errors::PRIVATE_FILE_NEEDS_NAME
        ))
    })?;
    let temp = path.with_file_name(format!(
        ".{}.{}.tmp",
        name.to_string_lossy(),
        hex::encode(rand::random::<[u8; 8]>())
    ));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options
        .open(&temp)
        .and_then(|mut file| {
            file.write_all(bytes)?;
            file.sync_all()
        })
        .and_then(|()| std::fs::rename(&temp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written.map_err(io)
}
async fn run(executable: &Path, args: &[&str], seconds: u64) -> Result<Vec<u8>, Error> {
    let mut command = tokio::process::Command::new(executable);
    command
        .args(args)
        .kill_on_drop(true)
        .stdin(std::process::Stdio::null());
    let out = tokio::time::timeout(Duration::from_secs(seconds), command.output())
        .await
        .map_err(|_| {
            Error::Unavailable(muster_agent::display!(
                daemon_errors::MULTICA_CONTAINER_OPERATION_TIMED_OUT_CHECK
            ))
        })?
        .map_err(io)?;
    if !out.status.success() {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::APPLE_CONTAINER_FAILED,
            operation = args.first().unwrap_or(&"operation"),
            status = out.status
        )));
    }
    Ok(out.stdout)
}
fn workspaces(c: &Config) -> String {
    let root = if c.mount_dir.is_empty() {
        &c.data_dir
    } else {
        &c.mount_dir
    };
    if c.managed {
        format!("{root}/workspaces")
    } else {
        root.clone()
    }
}
/// [`DAEMON_PROBE`] in a one-shot exec, bounded by `run`.
async fn daemon_running(manager: &Manager, c: &Config) -> bool {
    manager
        .command(&["exec", &c.container_name, "sh", "-c", DAEMON_PROBE], 5)
        .await
        .is_ok()
}
async fn install(manager: &Manager, c: &Config, create: bool) -> Result<(), Error> {
    manager.installation.stage(muster_agent::display!(
        multica_daemon::STAGE_PREPARING_DIRECTORIES
    ));
    image::prepare(manager, c).await?;
    let root = Path::new(&c.data_dir);
    let marker = root.join(".muster-owned");
    if root.exists()
        && std::fs::read_dir(root).map_err(io)?.next().is_some()
        && std::fs::read(&marker).ok().as_deref() != Some(b"muster-multica-v1")
    {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::CHOOSE_EMPTY_DATA_DIRECTORY_NEW_INSTALLATION
        )));
    }
    std::fs::create_dir_all(root).map_err(io)?;
    private_write(&marker, b"muster-multica-v1")?;
    for child in ["config", "workspaces"] {
        std::fs::create_dir_all(root.join(child)).map_err(io)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700)).map_err(io)?;
    }
    private_write(
        &root.join("runtime-command"),
        include_bytes!("../../../deploy/multica/runtime-command"),
    )?;
    if create {
        let shared = PathBuf::from(workspaces(c));
        host_state::plain_mount_sources(
            &shared_roots(c),
            [root, root.join("config").as_path(), shared.as_path()],
        )?;
        manager.installation.stage(muster_agent::display!(
            multica_daemon::STAGE_CREATING_CONTAINER
        ));
        manager
            .install_command(
                &[
                    "run",
                    "--detach",
                    "--init",
                    "--name",
                    &c.container_name,
                    "--cpus",
                    "2",
                    "--memory",
                    "2g",
                    "--volume",
                    &format!("{}:/muster", c.data_dir),
                    "--volume",
                    &format!("{0}:{0}", workspaces(c)),
                    "--volume",
                    &format!("{}/config:/root/.multica", c.data_dir),
                    "debian:bookworm-slim",
                    "sleep",
                    "infinity",
                ],
                180,
            )
            .await?;
    }
    manager.installation.stage(muster_agent::display!(
        multica_daemon::STAGE_INSTALLING_DEPENDENCIES
    ));
    manager.install_command(&["exec", &c.container_name, "sh", "-c",
        "set -eu; apt-get update -qq; apt-get install -y -qq curl ca-certificates socat git openssh-client; curl --proto '=https' --proto-redir '=https' -fsSL \"$1\" -o /tmp/multica-install.sh; bash /tmp/multica-install.sh; test -x /usr/local/bin/multica",
        "setup", &c.installer_url], 300).await?;
    manager
        .installation
        .stage(muster_agent::display!(multica_daemon::STAGE_WRITING_CONFIG));
    for (key, value) in [("server_url", &c.server_url), ("app_url", &c.app_url)] {
        if !value.is_empty() {
            manager
                .command(
                    &[
                        "exec",
                        &c.container_name,
                        "multica",
                        "config",
                        "set",
                        key,
                        value,
                    ],
                    15,
                )
                .await?;
        }
    }
    install_host(manager, c).await
}

/// Copy a host Multica CLI already installed on this Mac into the host-only
/// store (ADR 0014); `false` when none answers as Multica. Nothing is
/// downloaded, so maintenance may call it.
async fn provision_local_host_cli(manager: &Manager, c: &Config) -> Result<bool, Error> {
    #[cfg(test)]
    let mut candidates = manager.host_cli_candidates.clone().unwrap_or_default();
    #[cfg(not(test))]
    let mut candidates = Vec::new();
    if candidates.is_empty() {
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(PathBuf::from(home).join(".local/bin/multica"));
        }
        candidates.extend([
            PathBuf::from("/opt/homebrew/bin/multica"),
            PathBuf::from("/usr/local/bin/multica"),
        ]);
    }
    let roots = routes::mounted_roots(c);
    for candidate in candidates {
        // A copy the container could have written is never a source.
        if !candidate.is_absolute() || host_state::inside(&candidate, &roots) {
            continue;
        }
        if let Ok(version) = run(&candidate, &["--version"], 5).await
            && String::from_utf8_lossy(&version)
                .trim_start()
                .starts_with("multica ")
        {
            let target = host_state::host_cli(&manager.path, &roots)?;
            let temp = target.with_file_name(".multica.tmp");
            let _ = std::fs::remove_file(&temp);
            std::fs::copy(&candidate, &temp).map_err(io)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&temp, std::fs::Permissions::from_mode(0o755))
                    .map_err(io)?;
            }
            std::fs::rename(&temp, &target).map_err(io)?;
            return Ok(true);
        }
    }
    Ok(false)
}

/// Install the host Multica CLI into the host-only store beside the
/// configuration, never into the data root the container mounts (ADR 0014).
async fn install_host(manager: &Manager, c: &Config) -> Result<(), Error> {
    manager.installation.stage(muster_agent::display!(
        multica_daemon::STAGE_INSTALLING_HOST_CLI
    ));
    if provision_local_host_cli(manager, c).await? {
        return Ok(());
    }
    if c.installer_url.is_empty() {
        return Err(Error::Invalid(muster_agent::display!(
            daemon_errors::ENTER_TRUSTED_HTTPS_MULTICA_INSTALLER_URL
        )));
    }
    let roots = routes::mounted_roots(c);
    let bin = host_state::host_bin(&manager.path, &roots)?;
    let installer = host_state::installer(&manager.path, &roots)?;
    let _ = std::fs::remove_file(&installer);
    let result = async {
        manager
            .installation
            .run(
                tokio::process::Command::new("/usr/bin/curl")
                    .args([
                        "--proto",
                        "=https",
                        "--proto-redir",
                        "=https",
                        "-fsSL",
                        &c.installer_url,
                        "-o",
                    ])
                    .arg(&installer),
                60,
            )
            .await?;
        manager
            .installation
            .run(
                tokio::process::Command::new("/bin/bash")
                    .arg(&installer)
                    .env("MULTICA_BIN_DIR", &bin),
                120,
            )
            .await
    }
    .await;
    let _ = std::fs::remove_file(&installer);
    result?;
    if !bin.join("multica").is_file() {
        return Err(Error::Unavailable(muster_agent::display!(
            daemon_errors::HOST_MULTICA_CLI_INSTALLATION_FAILED
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bridge_start_selects_native_claude_without_changing_legacy_daemons() {
        let mut c = Config::default();
        assert!(
            !daemon_start_args(&c)
                .iter()
                .any(|a| a.contains("MULTICA_NATIVE_CLAUDE_PATH"))
        );
        c.runtime_bridge = true;
        let args = daemon_start_args(&c);
        assert!(
            args.contains(&"MULTICA_NATIVE_CLAUDE_PATH=/usr/local/bin/muster-native-claude".into())
        );
        assert!(args.contains(&"MULTICA_CODEX_PATH=/usr/local/bin/codex".into()));
        assert!(!args.iter().any(|a| a.starts_with("MULTICA_CLAUDE_PATH=")));
    }
    #[cfg(unix)]
    fn request(path: &Path) -> v1::MulticaRequest {
        v1::MulticaRequest {
            data_dir: path.to_string_lossy().into_owned(),
            container_name: "muster-multica".into(),
            app_url: "https://scheduler.example.invalid".into(),
            ..Default::default()
        }
    }
    // The data folder is mounted as `source:destination` in Apple's container
    // runtime, so no path with a drive letter can name it.
    #[cfg(unix)]
    #[test]
    fn config_rejects_injection_and_unsafe_paths() {
        let old = Config::default();
        let mut r = request(Path::new("/tmp/Multica Data"));
        assert!(validate(r.clone(), &old).is_ok());
        for path in [
            "relative",
            "/",
            "/tmp/../home",
            "/tmp/a:b",
            "/tmp/a,b",
            "/tmp/a\nb",
        ] {
            r.data_dir = path.into();
            assert!(validate(r.clone(), &old).is_err(), "{path}");
        }
        r = request(Path::new("/tmp/Multica"));
        r.container_name = "--help".into();
        assert!(validate(r.clone(), &old).is_err());
        r.container_name = "mlt;touch bad".into();
        assert!(validate(r.clone(), &old).is_err());
        r.container_name = "mlt".into();
        for url in [
            "http://scheduler.example.invalid",
            "https://user:secret@scheduler.example.invalid",
            "file:///tmp/a",
        ] {
            r.app_url = url.into();
            assert!(validate(r.clone(), &old).is_err());
        }
    }
    #[cfg(unix)] // As above: a Windows folder is refused.
    #[test]
    fn config_survives_restart_without_embedding_credentials() {
        let dir = tempfile::tempdir().unwrap();
        let m = Manager::new(dir.path());
        let c = validate(request(&dir.path().join("data")), &Config::default()).unwrap();
        m.save(&c).unwrap();
        assert_eq!(
            Manager::new(dir.path()).load().unwrap().data_dir,
            c.data_dir
        );
        assert!(default_root().ends_with("/Documents/Multica"));
    }
    #[cfg(unix)] // As above: a Windows folder is refused.
    #[test]
    fn adopted_native_bridge_survives_settings_save_and_restart() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Manager::new(dir.path());
        let mut old: Config = serde_json::from_str(
            r#"{"managed":false,"runtime_bridge":true,"keep_alive":true,"container_name":"mlt"}"#,
        )
        .unwrap();
        old.data_dir = dir.path().join("data").to_string_lossy().into_owned();
        let saved = validate(request(Path::new(&old.data_dir)), &old).unwrap();
        manager.save(&saved).unwrap();
        let restored = Manager::new(dir.path()).load().unwrap();
        assert!(!restored.managed);
        assert!(restored.runtime_bridge);
        assert!(
            daemon_start_args(&restored)
                .iter()
                .any(|a| a == "MULTICA_CODEX_PATH=/usr/local/bin/codex")
        );
    }
    fn route_request(provider: &str, kind: v1::multica_route::Kind) -> v1::MulticaRoute {
        v1::MulticaRoute {
            provider: provider.into(),
            kind: kind as i32,
            ..Default::default()
        }
    }
    /// A native executable that is never run.
    #[cfg(unix)]
    fn native_fixture(path: &Path) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"\xcf\xfa\xed\xfe").unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_path_buf()
    }
    /// A host whose only runtime is the native CLI `cli`.
    fn fixture_host(cli: &Path) -> impl Fn(&str) -> native_runtime::Inventory {
        move |_: &str| native_runtime::Inventory {
            desktop: Some(false),
            cli: Some(cli.to_path_buf()),
            orca: None,
        }
    }
    #[cfg(unix)]
    #[test]
    fn routes_default_to_auto_and_survive_saves_and_restarts() {
        use native_runtime::{Route, RouteKind};
        use v1::multica_route::Kind;
        let dir = tempfile::tempdir().unwrap();
        let manager = Manager::new(dir.path());
        let cli = native_fixture(&dir.path().join("host-bin/fixture-cli"));
        let fixture_host = fixture_host(&cli);
        let fixture_host = &fixture_host;
        let data = dir.path().join("Multica");
        // A configuration written before archived ADR 0374 has no routes.
        std::fs::write(
            &manager.path,
            serde_json::json!({"data_dir": data, "container_name": "mlt", "runtime_bridge": true})
                .to_string(),
        )
        .unwrap();
        let old = manager.load().unwrap();
        assert!(old.routes.is_empty());
        for provider in ["codex", "claude"] {
            assert_eq!(old.route(provider), Some(Route::default()));
        }

        let mut gateway = route_request("codex", Kind::MusterGateway);
        gateway.gateway_version = " example/coding ".into();
        gateway.custom_path = "/ignored".into();
        manager.set_route(gateway, fixture_host).unwrap();
        let stored = Manager::new(dir.path()).load().unwrap();
        assert_eq!(
            stored.route("codex"),
            Some(Route {
                kind: RouteKind::MusterGateway,
                gateway_version: "example/coding".into(),
                custom_path: PathBuf::new(),
            })
        );
        assert_eq!(stored.route("claude"), Some(Route::default()));
        assert!(stored.runtime_bridge);

        // A SAVE or INSTALL, including one from a shell without routes,
        // keeps them.
        let saved = validate(request(Path::new(&stored.data_dir)), &stored).unwrap();
        assert_eq!(saved.routes, stored.routes);

        // Refused choices change nothing, among them a custom program in a
        // root the container can write.
        let mounted = native_fixture(&data.join("workspaces/codex"));
        let mut in_mount = route_request("codex", Kind::Custom);
        in_mount.custom_path = mounted.to_string_lossy().into_owned();
        let mut outside = in_mount.clone();
        outside.custom_path = cli.to_string_lossy().into_owned();
        for refused in [
            route_request("claude", Kind::Desktop),
            route_request("codex", Kind::Orca),
            route_request("claude", Kind::Custom),
            route_request("kiro", Kind::Cli),
            in_mount,
            v1::MulticaRoute {
                provider: "codex".into(),
                kind: 99,
                ..Default::default()
            },
        ] {
            assert!(
                manager.set_route(refused.clone(), fixture_host).is_err(),
                "{refused:?}"
            );
        }
        assert_eq!(manager.load().unwrap().routes, stored.routes);
        manager.set_route(outside, fixture_host).unwrap();
        assert_eq!(
            manager.load().unwrap().route("codex").unwrap().custom_path,
            cli
        );

        // Back to automatic removes the entry and the key.
        manager
            .set_route(route_request("codex", Kind::Auto), fixture_host)
            .unwrap();
        let text = std::fs::read_to_string(&manager.path).unwrap();
        assert!(!text.contains("routes"), "{text}");
    }
    #[test]
    fn routes_need_an_installed_configuration() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Manager::new(dir.path());
        assert!(
            manager
                .set_route(
                    route_request("codex", v1::multica_route::Kind::Cli),
                    fixture_host(Path::new("/unused"))
                )
                .is_err()
        );
        assert!(
            !manager.path.exists(),
            "a route must not create the file that decides container adoption"
        );
    }
    #[test]
    fn a_route_from_a_newer_daemon_is_unavailable_not_automatic() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Manager::new(dir.path());
        std::fs::write(
            &manager.path,
            r#"{"container_name":"mlt","routes":{"codex":{"kind":"future-route","detail":1}}}"#,
        )
        .unwrap();
        let c = manager.load().unwrap();
        assert_eq!(c.route("codex"), None);
        assert_eq!(c.route("claude"), Some(native_runtime::Route::default()));
    }
    #[test]
    fn migration_requires_removed_old_root_and_matching_mounts() {
        let dir = tempfile::tempdir().unwrap();
        let old_path = dir.path().join("legacy");
        let new_path = dir.path().join("Documents Multica");
        std::fs::create_dir(&old_path).unwrap();
        std::fs::write(old_path.join("task"), "keep").unwrap();
        let old = Config {
            data_dir: old_path.to_string_lossy().into(),
            ..Default::default()
        };
        let mut new = Config {
            data_dir: new_path.to_string_lossy().into(),
            ..Default::default()
        };
        let mut row = serde_json::json!({"configuration":{"mounts":[{"source":new_path,"destination":new_path}]}});
        assert!(accept_migrated_root(&old, &new, &row).is_err());
        assert_eq!(std::fs::read(old_path.join("task")).unwrap(), b"keep");
        assert!(!new_path.exists());
        std::fs::rename(&old_path, &new_path).unwrap();
        accept_migrated_root(&old, &new, &row).unwrap();
        assert!(!old_path.exists());
        assert_eq!(std::fs::read(new_path.join("task")).unwrap(), b"keep");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&new_path, &old_path).unwrap();
            assert!(accept_migrated_root(&old, &new, &row).is_err());
            std::fs::remove_file(&old_path).unwrap();
        }
        row["configuration"]["mounts"][0]["destination"] = serde_json::json!(old_path);
        assert!(accept_migrated_root(&old, &new, &row).is_err());
        new.managed = true;
        row["configuration"]["mounts"] = serde_json::json!([
            {"source":new_path,"destination":"/muster"},
            {"source":new_path.join("config"),"destination":"/root/.multica"},
            {"source":new_path.join("workspaces"),"destination":new_path.join("workspaces")}
        ]);
        accept_migrated_root(&old, &new, &row).unwrap();
        row["configuration"]["mounts"][2]["source"] =
            serde_json::json!(old_path.join("workspaces"));
        assert!(accept_migrated_root(&old, &new, &row).is_err());
    }
}

#[cfg(all(test, unix))]
mod lifecycle_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn progress_is_available_while_mutations_remain_exclusive() {
        let dir = tempfile::tempdir().unwrap();
        let manager = Manager::new(dir.path());
        let _gate = manager.gate.lock().await;
        let _attempt = manager.installation.begin();
        let progress = manager
            .request(
                v1::MulticaRequest {
                    action: v1::multica_request::Action::Progress as i32,
                    ..Default::default()
                },
                Path::new("unused"),
            )
            .await
            .unwrap();
        assert!(progress.installation.unwrap().busy);
        assert!(
            manager
                .request(
                    v1::MulticaRequest {
                        action: v1::multica_request::Action::Install as i32,
                        ..Default::default()
                    },
                    Path::new("unused")
                )
                .await
                .is_err()
        );
        assert!(manager.installation.snapshot().busy);
        manager.installation.finish(None);
    }

    /// A container that starts when asked and runs the daemon on request,
    /// logging each call to `<dir>/calls`.
    fn supervised_container(dir: &Path) -> PathBuf {
        let script = dir.join("container-fixture");
        std::fs::write(
            &script,
            r#"#!/bin/sh
set -eu
root=$(dirname "$0")
printf '%s\n' "$*" >> "$root/calls"
case "$1" in
list)
  test -f "$root/runtime" || exit 1
  state=stopped
  test ! -f "$root/running" || state=running
  boot=$(cat "$root/boot" 2>/dev/null || true)
  printf '[{"id":"mlt","status":{"state":"%s","startedDate":"%s"}}]' "$state" "$boot"
  ;;
system) touch "$root/runtime" ;;
start) touch "$root/running" ;;
exec)
  if [ "$2" = -i ]; then
    # A guest shell: answer each request as the guest would, and record it.
    test ! -f "$root/no-shell" || exit 1
    while IFS= read -r s && IFS= read -r n; do
      while [ "$n" -gt 0 ]; do IFS= read -r a; n=$((n-1)); done
      printf '%s\n' "$s" >> "$root/shell-calls"
      case $s in
        *daemon.pid*) if [ -f "$root/daemon" ]; then echo 'done 0'; else echo 'done 1'; fi ;;
        *) echo 'done 0' ;;
      esac
    done
    exit 0
  fi
  case "$*" in
    *'multica daemon start'*) touch "$root/daemon" ;;
    *'/proc/'*) test -f "$root/daemon" ;;
    *) exit 0 ;;
  esac
  ;;
*) exit 1 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        script
    }

    #[tokio::test]
    async fn supervision_restarts_only_stopped_services_and_is_opt_in() {
        let dir = tempfile::tempdir().unwrap();
        let mut manager = Manager::new(dir.path());
        manager.executable = Some(supervised_container(dir.path()));
        let mut config = Config {
            container_name: "mlt".into(),
            data_dir: dir.path().join("work").to_string_lossy().into_owned(),
            ..Default::default()
        };
        manager.save(&config).unwrap();
        manager.maintain(Path::new("unused.sock")).await;
        assert!(!dir.path().join("calls").exists());
        config.keep_alive = true;
        manager.save(&config).unwrap();
        manager.maintain(Path::new("unused.sock")).await;
        assert!(dir.path().join("running").exists());
        assert!(dir.path().join("daemon").exists());
        manager.maintain(Path::new("unused.sock")).await;
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        assert_eq!(calls.lines().filter(|s| s.starts_with("start ")).count(), 1);
        assert_eq!(
            calls
                .lines()
                .filter(|s| s.contains("multica daemon start"))
                .count(),
            1
        );
        assert_eq!(
            calls
                .lines()
                .filter(|s| s.starts_with("system start"))
                .count(),
            1
        );
        assert!(!calls.contains("install"));
        assert!(!calls.contains("restart"));
        std::fs::remove_file(dir.path().join("daemon")).unwrap();
        manager.maintain(Path::new("unused.sock")).await;
        assert!(dir.path().join("daemon").exists());
        assert!(manager.last_error.lock().unwrap().is_empty());
    }

    /// A running container with a known start time and a running daemon,
    /// supervised by keep-alive.
    fn supervised_start(dir: &Path) -> Manager {
        let mut manager = Manager::new(dir);
        manager.executable = Some(supervised_container(dir));
        for state in ["runtime", "running", "daemon"] {
            std::fs::write(dir.join(state), "").unwrap();
        }
        std::fs::write(dir.join("boot"), "2026-01-01T00:00:00Z").unwrap();
        manager
            .save(&Config {
                container_name: "mlt".into(),
                data_dir: dir.join("work").to_string_lossy().into_owned(),
                keep_alive: true,
                ..Default::default()
            })
            .unwrap();
        manager
    }

    fn count(dir: &Path, file: &str, needle: &str) -> usize {
        std::fs::read_to_string(dir.join(file))
            .unwrap_or_default()
            .lines()
            .filter(|s| s.contains(needle))
            .count()
    }

    #[tokio::test]
    async fn supervision_probes_through_one_guest_shell_per_container_start() {
        let dir = tempfile::tempdir().unwrap();
        let manager = supervised_start(dir.path());
        let pass = || manager.maintain(Path::new("unused.sock"));
        for _ in 0..101 {
            pass().await;
        }
        let calls = |needle| count(dir.path(), "calls", needle);
        let probes = || count(dir.path(), "shell-calls", "daemon.pid");
        assert_eq!(
            calls("list "),
            101,
            "the container is still watched every pass"
        );
        assert_eq!(calls("exec "), 1, "one exec opened the shell");
        assert_eq!(calls("exec -i mlt sh -c "), 1);
        assert_eq!(probes(), 101, "the daemon is probed every pass");
        assert_eq!(
            calls("config get"),
            0,
            "supervision never reads the guest's URLs"
        );
        // A daemon that exits is started on the next pass.
        std::fs::remove_file(dir.path().join("daemon")).unwrap();
        pass().await;
        assert_eq!(calls("multica daemon start"), 1);
        assert!(dir.path().join("daemon").exists());
        pass().await;
        assert_eq!(probes(), 103);
        assert_eq!(calls("exec "), 2, "only the start was a one-shot exec");
        // A restarted container gets a new shell.
        std::fs::write(dir.path().join("boot"), "2026-01-01T00:05:00Z").unwrap();
        pass().await;
        assert_eq!(calls("exec -i mlt sh -c "), 2);
        assert_eq!(probes(), 104);
        assert!(manager.last_error.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn without_a_guest_shell_a_seen_daemon_is_probed_at_most_every_five_minutes() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("no-shell"), "").unwrap();
        let manager = supervised_start(dir.path());
        // The probe spans several lines; only its first names the pid file.
        let probes = || count(dir.path(), "calls", "daemon.pid");
        let pass = || manager.maintain(Path::new("unused.sock"));
        pass().await;
        assert_eq!(probes(), 1);
        for _ in 0..100 {
            pass().await;
        }
        assert_eq!(count(dir.path(), "calls", "list "), 101);
        assert_eq!(probes(), 1, "a seen daemon is not probed every pass");
        assert_eq!(
            count(dir.path(), "calls", "exec -i"),
            1,
            "a shell that failed is not reopened every pass"
        );
        // A daemon that exits inside the same start waits for the recheck.
        std::fs::remove_file(dir.path().join("daemon")).unwrap();
        pass().await;
        assert_eq!(probes(), 1);
        manager.daemon_seen.lock().unwrap().as_mut().unwrap().at -= DAEMON_RECHECK;
        pass().await;
        assert_eq!(probes(), 2);
        assert_eq!(count(dir.path(), "calls", "multica daemon start"), 1);
        assert!(dir.path().join("daemon").exists());
        pass().await;
        assert_eq!(probes(), 3, "a daemon this pass started is confirmed");
        pass().await;
        assert_eq!(probes(), 3);
        // A restarted container is probed at once.
        std::fs::write(dir.path().join("boot"), "2026-01-01T00:05:00Z").unwrap();
        pass().await;
        assert_eq!(probes(), 4);
        assert!(manager.last_error.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn a_stopped_container_mounts_its_data_image_before_starting() {
        for mount_status in [1, 0] {
            let dir = tempfile::tempdir().unwrap();
            let mut manager = Manager::new(dir.path());
            manager.executable = Some(supervised_container(dir.path()));
            manager.disk_tools = Some(image::fake_tools(dir.path(), mount_status));
            let root = dir.path().join("Multica");
            std::fs::create_dir(dir.path().join("Multica.sparsebundle")).unwrap();
            manager
                .save(&Config {
                    container_name: "mlt".into(),
                    data_dir: root.to_string_lossy().into_owned(),
                    keep_alive: true,
                    ..Default::default()
                })
                .unwrap();
            manager.maintain(Path::new("unused.sock")).await;
            let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
            let position = |prefix: &str| calls.lines().position(|s| s.starts_with(prefix));
            let attach = position("hdiutil attach -nomount").unwrap();
            let mount = position("mount_apfs -o nobrowse,noowners").unwrap();
            assert!(attach < mount);
            if mount_status == 0 {
                assert!(mount < position("start mlt").unwrap());
                assert!(manager.last_error.lock().unwrap().is_empty());
            } else {
                assert_eq!(position("start "), None);
                assert!(!root.exists());
                assert!(manager.last_error.lock().unwrap().contains("data image"));
            }
        }
    }

    /// A stopped installed container whose recorded bind mounts are the data
    /// root, its `config` and its `workspaces`, as `install` creates them.
    #[cfg(unix)]
    fn mounted_container(dir: &Path, data: &Path) -> PathBuf {
        let script = dir.join("container-fixture");
        let mounts = serde_json::json!([
            {"source": data, "destination": "/muster"},
            {"source": data.join("config"), "destination": "/root/.multica"},
            {"source": data.join("workspaces"), "destination": data.join("workspaces")},
        ]);
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
set -eu
root=$(dirname "$0")
printf '%s\n' "$*" >> "$root/calls"
case "$1" in
list) printf '%s' '[{{"id":"mlt","status":{{"state":"stopped"}},"configuration":{{"mounts":{mounts}}}}}]' ;;
*) exit 0 ;;
esac
"#
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        script
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_container_never_starts_or_is_created_over_a_linked_mount_source() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("Multica");
        let victim = dir.path().join("victim");
        for path in [data.join("config"), data.join("workspaces"), victim.clone()] {
            std::fs::create_dir_all(&path).unwrap();
        }
        let mut manager = Manager::new(dir.path());
        manager.executable = Some(mounted_container(dir.path(), &data));
        let c = Config {
            container_name: "mlt".into(),
            data_dir: data.to_string_lossy().into_owned(),
            managed: true,
            keep_alive: true,
            ..Default::default()
        };
        manager.save(&c).unwrap();
        let calls = || std::fs::read_to_string(dir.path().join("calls")).unwrap_or_default();

        // A task replaced `config` with a link to a host directory: Apple
        // `container` would mount the link's target at the next start.
        std::fs::rename(data.join("config"), data.join("config-moved")).unwrap();
        std::os::unix::fs::symlink(&victim, data.join("config")).unwrap();
        manager.maintain(Path::new("unused.sock")).await;
        assert!(
            !calls().lines().any(|line| line.starts_with("start ")),
            "{}",
            calls()
        );
        let error = manager.last_error.lock().unwrap().clone();
        assert!(error.contains("not a plain directory"), "{error}");

        // Install never creates a container over the link either.
        std::fs::write(data.join(".muster-owned"), b"muster-multica-v1").unwrap();
        manager.host_cli_candidates = Some(vec![fake_host_cli(dir.path())]);
        assert!(install(&manager, &c, true).await.is_err());
        assert!(
            !calls().lines().any(|line| line.starts_with("run ")),
            "{}",
            calls()
        );
        assert!(std::fs::read_dir(&victim).unwrap().next().is_none());

        // Restored as a directory, the container starts again.
        std::fs::remove_file(data.join("config")).unwrap();
        std::fs::rename(data.join("config-moved"), data.join("config")).unwrap();
        manager.maintain(Path::new("unused.sock")).await;
        assert!(
            calls().lines().any(|line| line == "start mlt"),
            "{}",
            calls()
        );
    }

    fn fake_container(root: &Path, fail_run: bool) -> PathBuf {
        let script = root.join("container");
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
printf '%s\n' "$*" >> "{calls}"
case "$1" in
  run) exit {run} ;;
  exec) exit 0 ;;
  list) echo '[]'; exit 0 ;;
  *) exit 0 ;;
esac
"#,
                calls = root.join("calls").display(),
                run = if fail_run { 7 } else { 0 }
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        script
    }

    fn fake_host_cli(root: &Path) -> PathBuf {
        let script = root.join("multica-fixture");
        std::fs::write(&script, "#!/bin/sh\nprintf 'multica 0.6.5\\n'\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    #[tokio::test]
    async fn install_creates_the_root_container_and_host_cli_in_stages() {
        let dir = tempfile::tempdir().unwrap();
        let mut manager = Manager::new(dir.path());
        manager.executable = Some(fake_container(dir.path(), false));
        manager.host_cli_candidates = Some(vec![fake_host_cli(dir.path())]);
        let data = dir.path().join("Multica");
        let c = Config {
            data_dir: data.to_string_lossy().into_owned(),
            container_name: "muster-multica".into(),
            installer_url: "https://installer.example.invalid/multica.sh".into(),
            ..Default::default()
        };
        install(&manager, &c, true).await.unwrap();
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        assert!(
            calls.lines().any(|line| line.starts_with("run ")
                && line.split_whitespace().any(|arg| arg == "--init")),
            "new containers need an init to reap orphaned children"
        );
        assert_eq!(
            std::fs::read(data.join(".muster-owned")).unwrap(),
            b"muster-multica-v1"
        );
        for child in ["config", "workspaces"] {
            assert!(data.join(child).is_dir(), "{child}");
        }
        assert!(data.join("runtime-command").is_file());
        // The host CLI is kept beside the configuration, never in the data
        // root the container mounts (ADR 0014).
        assert!(!data.join("bin").exists());
        let host_cli = dir.path().join("multica-bin/multica");
        assert!(host_cli.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&host_cli).unwrap().permissions().mode() & 0o777,
                0o755
            );
        }
        let calls = std::fs::read_to_string(dir.path().join("calls")).unwrap();
        assert!(calls.contains("run --detach --init --name muster-multica"));
        assert!(calls.contains(&format!("{}:/muster", data.display())));
        assert!(calls.contains("bash /tmp/multica-install.sh"));
        let log = manager.installation.snapshot().log;
        for stage in [
            "Preparing the data directory and workspaces",
            "Downloading the container image and creating the container",
            "Installing the container dependencies and the Multica CLI",
            "Writing the Multica service configuration",
            "Installing the Multica CLI on this Mac",
        ] {
            assert!(log.contains(stage), "{stage}");
        }
    }

    #[tokio::test]
    async fn the_host_cli_is_copied_only_from_outside_the_data_root() {
        let dir = tempfile::tempdir().unwrap();
        let mut manager = Manager::new(dir.path());
        let data = dir.path().join("Multica");
        std::fs::create_dir_all(data.join("bin")).unwrap();
        let planted = fake_host_cli(&data.join("bin"));
        let c = Config {
            data_dir: data.to_string_lossy().into_owned(),
            ..Default::default()
        };
        let target = dir.path().join("multica-bin/multica");
        manager.host_cli_candidates = Some(vec![planted.clone(), "relative/multica".into()]);
        assert!(!provision_local_host_cli(&manager, &c).await.unwrap());
        assert!(!target.exists());
        let host = fake_host_cli(dir.path());
        manager.host_cli_candidates = Some(vec![planted, host.clone()]);
        assert!(provision_local_host_cli(&manager, &c).await.unwrap());
        assert_eq!(
            std::fs::read(&target).unwrap(),
            std::fs::read(&host).unwrap()
        );
    }

    #[tokio::test]
    async fn a_failed_container_run_keeps_the_partial_root_and_reports_it() {
        let dir = tempfile::tempdir().unwrap();
        let mut manager = Manager::new(dir.path());
        manager.executable = Some(fake_container(dir.path(), true));
        manager.host_cli_candidates = Some(vec![fake_host_cli(dir.path())]);
        let data = dir.path().join("Multica");
        let c = Config {
            data_dir: data.to_string_lossy().into_owned(),
            container_name: "muster-multica".into(),
            installer_url: "https://installer.example.invalid/multica.sh".into(),
            ..Default::default()
        };
        let error = install(&manager, &c, true).await.unwrap_err().to_string();
        assert!(
            error.contains("Installation command failed") && error.contains("7"),
            "{error}"
        );
        // No automatic rollback: a retry starts from this explicit partial state.
        assert!(data.join(".muster-owned").is_file());
        assert!(!manager.installation.snapshot().succeeded);
    }

    #[test]
    fn version_probe_is_one_printable_bounded_line() {
        assert_eq!(version_text(b"multica 0.6.5\nsecond\n"), "multica 0.6.5");
        assert_eq!(version_text(b"\n\n"), "");
        let noisy = version_text(b"multica\x1b[31m 0.6.5\r\n");
        assert!(!noisy.chars().any(char::is_control), "{noisy:?}");
        assert_eq!(version_text(&[b'x'; 400]).chars().count(), 120);
    }

    #[test]
    fn migration_is_required_only_when_the_mounts_do_not_serve_the_saved_root() {
        let data = "/Volumes/Fixture/Documents/Multica";
        let legacy = |source: &str, destination: &str| serde_json::json!({"configuration": {"mounts": [{"source": source, "destination": destination}]}});
        let mut c = Config {
            data_dir: data.into(),
            ..Default::default()
        };
        assert!(mounts_match(&c, &legacy(data, data)));
        assert!(!mounts_match(&c, &legacy("/tmp/other", "/tmp/other")));
        assert!(!mounts_match(&c, &serde_json::json!({})));
        c.managed = true;
        let managed = serde_json::json!({"configuration": {"mounts": [
            {"source": data, "destination": "/muster"},
            {"source": format!("{data}/config"), "destination": "/root/.multica"},
            {"source": format!("{data}/workspaces"), "destination": format!("{data}/workspaces")},
        ]}});
        assert!(mounts_match(&c, &managed));
        let mut missing = managed.clone();
        missing["configuration"]["mounts"]
            .as_array_mut()
            .unwrap()
            .pop();
        assert!(!mounts_match(&c, &missing));
    }

    #[tokio::test]
    async fn status_reports_migration_need_and_the_guest_version() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("container");
        std::fs::write(
            &script,
            r#"#!/bin/sh
case "$*" in
  'list --all --format json') echo '[{"id":"mlt","status":{"state":"running"},"configuration":{"mounts":[{"source":"/tmp/elsewhere","destination":"/tmp/elsewhere"}]}}]' ;;
  *'--version'*) printf 'multica 0.6.5\n' ;;
  *'test -x /usr/local/bin/multica'*) exit 0 ;;
  *) exit 0 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut manager = Manager::new(dir.path());
        manager.executable = Some(script);
        let data = dir.path().join("Multica");
        std::fs::create_dir_all(&data).unwrap();
        manager
            .save(&Config {
                data_dir: data.to_string_lossy().into_owned(),
                container_name: "mlt".into(),
                installed: true,
                ..Default::default()
            })
            .unwrap();
        let status = manager.status().await.unwrap();
        assert!(status.migration_required);
        assert_eq!(status.version, "multica 0.6.5");
    }

    #[tokio::test]
    async fn routes_are_offered_only_where_they_can_be_stored() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("Multica");
        std::fs::create_dir_all(&data).unwrap();
        let row = serde_json::json!([{
            "id": "mlt",
            "status": {"state": "running"},
            "configuration": {"mounts": [{"source": data, "destination": data}]},
        }]);
        let script = dir.path().join("container");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\ncase \"$*\" in\n  'list --all --format json') echo '{row}' ;;\n  *) exit 0 ;;\nesac\n"
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut manager = Manager::new(dir.path());
        manager.executable = Some(script);

        // An adopted container without a saved configuration: ROUTE would be
        // refused, so Settings is offered no route.
        let adopted = manager.status().await.unwrap();
        assert!(adopted.installed, "{adopted:?}");
        assert!(adopted.routes.is_empty());
        let route = v1::MulticaRoute {
            provider: "codex".into(),
            kind: v1::multica_route::Kind::Auto as i32,
            ..Default::default()
        };
        assert!(
            manager
                .set_route(route, |_: &str| -> native_runtime::Inventory {
                    unreachable!("no route is checked without a configuration")
                })
                .is_err()
        );

        // Once the configuration is saved, every provider's route is offered.
        manager
            .save(&Config {
                data_dir: data.to_string_lossy().into_owned(),
                container_name: "mlt".into(),
                ..Default::default()
            })
            .unwrap();
        let saved = manager.status().await.unwrap();
        let providers: Vec<&str> = saved.routes.iter().map(|r| r.provider.as_str()).collect();
        assert_eq!(providers, ["codex", "claude"]);
    }

    #[tokio::test]
    async fn daemon_detection_falls_back_to_the_guest_process_table() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("container");
        // A guest Multica that runs without a pid file is still running: the
        // process-table branch of the probe succeeds when the pid fast path
        // does not.
        std::fs::write(
            &script,
            r#"#!/bin/sh
case "$*" in
  *readlink*) exit 0 ;;
  *) exit 1 ;;
esac
"#,
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut manager = Manager::new(dir.path());
        manager.executable = Some(script);
        let c = Config {
            container_name: "mlt".into(),
            ..Default::default()
        };
        assert!(daemon_running(&manager, &c).await);
    }

    #[tokio::test]
    async fn daemon_detection_is_false_when_no_guest_process_matches() {
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("container");
        std::fs::write(&script, "#!/bin/sh\nexit 1\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut manager = Manager::new(dir.path());
        manager.executable = Some(script);
        let c = Config {
            container_name: "mlt".into(),
            ..Default::default()
        };
        assert!(!daemon_running(&manager, &c).await);
    }
}
