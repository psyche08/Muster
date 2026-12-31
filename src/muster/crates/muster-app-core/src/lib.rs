//! muster-app-core (ARCHITECTURE §3.7): the one runtime every app shell
//! hosts. The shell sends Intents and answers Effects; the core keeps all
//! state, talks to daemons over muster-rpc, and hands back ViewModels. On
//! phones it embeds the daemon (its own link); on desktops it talks to
//! musterd over the socket.

mod access;
pub mod app_update;
pub mod backend;
mod cache;
mod catalog;
mod chat_hosts;
mod daemon_text;
pub mod desktop_alerts;
pub mod desktop_language;
mod desktop_preferences;
pub mod desktop_presence;
pub mod desktop_startup;
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub mod desktop_update;
mod drafts;
mod locked_use_auth;
mod merge_groups;
#[cfg(target_os = "macos")]
mod orca_history;
#[cfg(feature = "conversation-preview")]
pub mod preview;
mod render;
mod send_diagnostics;
mod session_diagnostics;
mod state;
mod timeline;
mod trace;
mod update;
#[cfg(target_os = "macos")]
pub use update::file_guard::documents::is_policy_export_folder;
pub use update::file_guard::documents::read_policy_document;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use muster_proto::Message as _;
pub use muster_proto::app;
use tokio::sync::mpsc;

use crate::backend::Backend;
use crate::state::State;
use muster_agent::display_text::Text;

/// The English (`Display`) is what code compares and logs; a person sees
/// [`daemon_text::Shown::shown`], which renders a message the daemon named
/// in this app's language (archived ADR 0412 slice 3b).
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("invalid: {0}")]
    Invalid(Text),
    #[error("unavailable: {0}")]
    Unavailable(Text),
    #[error("unauthorized: {0}")]
    Unauthorized(Text),
    #[error("{0}")]
    Rpc(Text),
    /// A desktop app is held by another operation on that Mac.
    #[error("{0}")]
    Busy(Text),
}

impl Error {
    /// The message, without the kind this error adds in English.
    pub fn message(&self) -> &Text {
        match self {
            Error::Invalid(m)
            | Error::Unavailable(m)
            | Error::Unauthorized(m)
            | Error::Rpc(m)
            | Error::Busy(m) => m,
        }
    }
}

impl From<muster_rpc::Error> for Error {
    fn from(error: muster_rpc::Error) -> Self {
        match error {
            muster_rpc::Error::Remote {
                code,
                message,
                text,
            } => {
                let message = Text {
                    english: message,
                    named: text,
                };
                match code {
                    muster_proto::v1::error::Code::Unauthorized => Error::Unauthorized(message),
                    muster_proto::v1::error::Code::Invalid => Error::Invalid(message),
                    muster_proto::v1::error::Code::Busy => Error::Busy(message),
                    _ => Error::Rpc(message),
                }
            }
            other => Error::Unavailable(other.to_string().into()),
        }
    }
}

/// What the platform provides: rendering, effects, and the hardware keys.
pub trait Shell: Send + Sync + 'static {
    /// Viewers that handle private desktop alerts get category changes
    /// instead of ordinary Notify effects, even when visible but unfocused.
    fn desktop_alerts(&self) -> Option<&dyn desktop_alerts::Sink> {
        None
    }
    /// A desktop viewer with its own cache may use the desktop's shared
    /// Locked Use preference and OS user verification. Never a Presence key.
    fn local_locked_use_dir(&self) -> Option<&std::path::Path> {
        None
    }
    /// A standalone editor can exchange policy documents but has no
    /// extension adapter. Only the embedding shell chooses this at launch.
    #[cfg(target_os = "macos")]
    fn file_guard_documents_only(&self) -> bool {
        false
    }
    /// Fixed by the native client. The protocol has no channel selector.
    #[cfg(any(target_os = "macos", windows))]
    fn desktop_product(&self) -> desktop_update::Product {
        desktop_update::Product::Muster
    }
    /// A new ViewModel (encoded `app.ViewModel`).
    fn on_view(&self, view_model: &[u8]);
    /// Ordered Annex B access unit for the current local Remote lease.
    fn on_desktop_video(&self, _session: u64, _unit: &[u8]) {}
    /// A synchronous decoder can reject the current stream. Asynchronous
    /// platform layers keep their existing submission callback.
    fn submit_desktop_video(&self, session: u64, unit: &[u8]) -> bool {
        self.on_desktop_video(session, unit);
        true
    }
    /// Perform an Effect (encoded `app.Effect`) and answer with `effect_result`.
    fn on_effect(&self, id: u64, effect: &[u8]);
    /// The device key as a 65-byte X9.63 point; `None` uses a software key
    /// kept in the store (development only).
    fn hw_public_key(&self) -> Option<Vec<u8>>;
    /// ECDSA-P256-SHA256 with the device key, DER encoded.
    fn hw_sign(&self, message: &[u8]) -> Option<Vec<u8>>;
    /// The presence key's public point, if the platform has one.
    fn presence_public_key(&self) -> Option<Vec<u8>> {
        None
    }
}

#[derive(Clone, Debug)]
pub enum Mode {
    /// Own link inside the app (phones).
    Embedded {
        relay: Option<String>,
        name: String,
        kind: String,
        bind: SocketAddr,
        /// The app's release version, reported in settings and the
        /// heartbeat; empty = the crate's.
        version: String,
    },
    /// musterd on this machine (desktops).
    Socket { path: PathBuf },
}

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub dir: PathBuf,
    pub mode: Mode,
    pub allow_loopback: bool,
}

/// Everything that drives the reducer.
pub(crate) enum Loop {
    Intent(app::Intent),
    Msg(Box<update::Msg>),
    Effect(u64, app::EffectResult),
    Lifecycle(app::Lifecycle),
    Shutdown,
}

pub(crate) struct Ctx {
    pub shell: Arc<dyn Shell>,
    pub cache: Arc<cache::Cache>,
    pub backend: Arc<Backend>,
    pub tx: mpsc::UnboundedSender<Loop>,
}

pub struct AppCore {
    runtime: Option<tokio::runtime::Runtime>,
    tx: mpsc::UnboundedSender<Loop>,
    backend: Arc<Backend>,
}

impl AppCore {
    /// Starts the core: connects the backend and renders the first view.
    pub fn new(config: AppConfig, shell: Arc<dyn Shell>) -> Result<AppCore, Error> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("muster-core")
            .build()
            .map_err(|e| Error::Unavailable(format!("runtime: {e}").into()))?;
        let backend = runtime.block_on(Backend::connect(&config, shell.clone()))?;
        let backend = Arc::new(backend);
        let (tx, rx) = mpsc::unbounded_channel();
        let cache = {
            let _entered = runtime.enter();
            Arc::new(cache::Cache::new(config.dir.join("view-cache-v1")))
        };
        let ctx = Ctx {
            cache,
            shell,
            backend: backend.clone(),
            tx: tx.clone(),
        };
        runtime.spawn(run(rx, ctx, config.dir));
        Ok(AppCore {
            runtime: Some(runtime),
            tx,
            backend,
        })
    }

    /// Runs the core on an existing runtime (tests, or a host that has one).
    pub async fn start(config: AppConfig, shell: Arc<dyn Shell>) -> Result<AppCore, Error> {
        let backend = Arc::new(Backend::connect(&config, shell.clone()).await?);
        let (tx, rx) = mpsc::unbounded_channel();
        let ctx = Ctx {
            cache: Arc::new(cache::Cache::new(config.dir.join("view-cache-v1"))),
            shell,
            backend: backend.clone(),
            tx: tx.clone(),
        };
        tokio::spawn(run(rx, ctx, config.dir));
        Ok(AppCore {
            runtime: None,
            tx,
            backend,
        })
    }

    pub fn intent(&self, intent: app::Intent) {
        let _ = self.tx.send(Loop::Intent(intent));
    }

    /// An OS view may deliver input outside the shell's render loop. Bind
    /// it to one presentation without retaining the runtime or the window.
    /// The reducer checks the live device, session and grant on every event.
    pub fn desktop_input_sink(
        &self,
        device: String,
        session: u64,
    ) -> impl Fn(muster_proto::v1::desktop_session_request::Action) + 'static + use<> {
        use muster_proto::v1::{DesktopSessionRequest, desktop_session_request::Action};
        let tx = self.tx.clone();
        move |mut action| {
            match &mut action {
                Action::Pointer(p) => p.session = session,
                Action::Keyboard(k) => k.session = session,
                _ => return,
            }
            let _ = tx.send(Loop::Intent(app::Intent {
                it: Some(app::intent::It::DesktopSession(DesktopSessionRequest {
                    device: device.clone(),
                    action: Some(action),
                })),
            }));
        }
    }

    pub fn intent_bytes(&self, bytes: &[u8]) -> Result<(), Error> {
        let intent = app::Intent::decode(bytes)
            .map_err(|e| Error::Invalid(format!("intent: {e}").into()))?;
        self.intent(intent);
        Ok(())
    }

    pub fn effect_result(&self, id: u64, result: app::EffectResult) {
        let _ = self.tx.send(Loop::Effect(id, result));
    }

    pub fn effect_result_bytes(&self, id: u64, bytes: &[u8]) -> Result<(), Error> {
        let result = app::EffectResult::decode(bytes)
            .map_err(|e| Error::Invalid(format!("effect result: {e}").into()))?;
        self.effect_result(id, result);
        Ok(())
    }

    pub fn lifecycle(&self, event: app::Lifecycle) {
        let _ = self.tx.send(Loop::Lifecycle(event));
    }

    pub fn lifecycle_raw(&self, event: u32) {
        if let Ok(event) = app::Lifecycle::try_from(event as i32) {
            self.lifecycle(event);
        }
    }

    pub fn backend(&self) -> &Arc<Backend> {
        &self.backend
    }

    pub fn shutdown(mut self) {
        let _ = self.tx.send(Loop::Shutdown);
        if let Some(runtime) = self.runtime.take() {
            let backend = self.backend.clone();
            runtime.block_on(async move { backend.shutdown().await });
            runtime.shutdown_timeout(std::time::Duration::from_secs(2));
        }
    }
}

async fn run(mut rx: mpsc::UnboundedReceiver<Loop>, ctx: Ctx, dir: PathBuf) {
    let mut state = State::new(ctx.backend.is_embedded(), ctx.backend.device_id());
    if cfg!(any(target_os = "macos", target_os = "windows")) && !state.embedded {
        state.locked_use_auth = Some(match ctx.shell.local_locked_use_dir() {
            Some(root) => locked_use_auth::Preference::local(root),
            None => locked_use_auth::Preference::load(&dir),
        });
    }
    #[cfg(target_os = "macos")]
    if !state.embedded
        && let Some(home) = std::env::home_dir()
    {
        state.orca_separate_history = orca_history::enabled(&home);
    }
    state.desktop_preferences = desktop_preferences::Preferences::load(&dir);
    if state.menu.supported {
        state.menu.seen = update::menu_bar::Seen::load(&dir);
        state.menu.dismissed = update::menu_bar::Seen::load_dismissed(&dir);
    }
    state.app_update = app_update::Reminder::load(&dir, state.embedded);
    update::init(&mut state, &ctx);
    let tick_tx = ctx.tx.clone();
    let ticker = tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
            if tick_tx
                .send(Loop::Msg(Box::new(update::Msg::CodeTick)))
                .is_err()
            {
                break;
            }
        }
    });
    let mut renderer = render::Renderer::default();
    renderer.push(&state, &ctx);
    'running: while let Some(mut item) = rx.recv().await {
        // One short display frame coalesces bursts without delaying effects or
        // losing reducer events. The deadline never extends under continuous load.
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_millis(16);
        loop {
            match item {
                Loop::Intent(intent) => update::intent(&mut state, &ctx, intent),
                Loop::Msg(msg) => update::msg(&mut state, &ctx, *msg),
                Loop::Effect(id, result) => update::effect_result(&mut state, &ctx, id, result),
                Loop::Lifecycle(event) => update::lifecycle(&mut state, &ctx, event),
                Loop::Shutdown => break 'running,
            }
            update::receiver::retire_stale(&mut state);
            desktop_alerts::retire_stale(&mut state, &ctx);
            update::desktop_session::release_hidden(&mut state);
            update::terminal_history::release_hidden(&mut state);
            update::terminal_paste::release_stale(&mut state);
            update::terminal_mouse::sync(&mut state);
            if state.desktop_session.as_ref().is_some_and(|s| {
                s.opened_from == app::Screen::Device
                    && (state.screen != app::Screen::Device || state.target() != s.device)
            }) {
                state.desktop_session = None;
            }
            if tokio::time::Instant::now() >= deadline {
                break;
            }
            match tokio::time::timeout_at(deadline, rx.recv()).await {
                Ok(Some(next)) => item = next,
                _ => break,
            }
        }
        update::translation::observe(&mut state, &ctx);
        update::flush_chat_cache(&mut state, &ctx);
        renderer.push(&state, &ctx);
    }
    update::flush_chat_cache(&mut state, &ctx);
    state.cancel_all();
    ticker.abort();
}

/// Check the two canonical challenge encodings the app core hands to a
/// desktop presence signer. The OS shell still authorizes every signature.
pub fn is_presence_challenge(message: &[u8]) -> bool {
    if desktop_presence::canonical_rpc(message).is_some() {
        return true;
    }
    let Some(payload) = message.strip_prefix(b"MUSTER-LOCKED-USE-V1\0") else {
        return false;
    };
    muster_core::locked_use::Challenge::decode(payload)
        .is_ok_and(|c| c.signing_message() == message)
}

#[cfg(test)]
mod presence_encoding_tests {
    use super::is_presence_challenge;
    use muster_proto::v1::request::Req;

    #[test]
    fn signer_accepts_canonical_requests_and_rejects_arbitrary_payloads() {
        let challenge = muster_proto::presence_message(9, &Req::DeviceInfo(Default::default()));
        assert!(is_presence_challenge(&challenge));
        for bytes in [
            b"arbitrary".as_slice(),
            b"MUSTER-PRESENCE-V1",
            b"MUSTER-LOCKED-USE-V1\0invalid",
        ] {
            assert!(!is_presence_challenge(bytes));
        }
        let mut malformed = challenge;
        malformed.push(0);
        assert!(!is_presence_challenge(&malformed));
    }
}
