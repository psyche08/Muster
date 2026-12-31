//! A desktop connection owns the local socket client, never the daemon.
//! View callbacks run on Tokio, outside the UI thread.
use async_channel::{Receiver, Sender};
use muster_app_core::{AppConfig, AppCore, Mode, Shell, app, desktop_alerts};
use muster_proto::Message;
use std::{
    fs::File,
    path::PathBuf,
    sync::{Arc, Mutex},
};

#[cfg(any(target_os = "linux", all(target_os = "macos", test)))]
pub(crate) mod linux_video;
#[cfg(target_os = "macos")]
mod video;

pub enum Event {
    View,
    Alert(desktop_alerts::Event),
    Effect(u64, Box<app::Effect>),
    Invalid,
}

struct Callbacks {
    #[cfg(any(target_os = "macos", windows))]
    desktop_dir: PathBuf,
    #[cfg(target_os = "macos")]
    video: video::Decoder,
    #[cfg(target_os = "linux")]
    video: linux_video::Decoder,
    tx: Sender<Event>,
    // At most one pending full snapshot, even if the window stops drawing.
    latest: Mutex<Option<Box<app::ViewModel>>>,
}

impl desktop_alerts::Sink for Callbacks {
    fn on_alert(&self, event: desktop_alerts::Event) {
        let _ = self.tx.try_send(Event::Alert(event));
    }
}

impl Shell for Callbacks {
    fn desktop_alerts(&self) -> Option<&dyn desktop_alerts::Sink> {
        Some(self)
    }
    #[cfg(any(target_os = "macos", windows))]
    fn local_locked_use_dir(&self) -> Option<&std::path::Path> {
        Some(&self.desktop_dir)
    }
    #[cfg(target_os = "macos")]
    fn file_guard_documents_only(&self) -> bool {
        true
    }
    #[cfg(any(target_os = "macos", windows))]
    fn desktop_product(&self) -> muster_app_core::desktop_update::Product {
        muster_app_core::desktop_update::Product::Gpui
    }
    #[cfg(target_os = "macos")]
    fn on_desktop_video(&self, session: u64, unit: &[u8]) {
        // H.264 reference frames cannot be coalesced like snapshots.
        self.video.submit(session, unit);
    }
    #[cfg(target_os = "linux")]
    fn submit_desktop_video(&self, session: u64, unit: &[u8]) -> bool {
        self.video.submit(session, unit, &self.tx)
    }
    #[cfg(target_os = "linux")]
    fn on_desktop_video(&self, session: u64, unit: &[u8]) {
        if unit.is_empty() {
            self.video.close(session);
        }
    }

    fn hw_public_key(&self) -> Option<Vec<u8>> {
        None
    }
    fn hw_sign(&self, _: &[u8]) -> Option<Vec<u8>> {
        None
    }

    fn on_view(&self, bytes: &[u8]) {
        let Ok(vm) = app::ViewModel::decode(bytes) else {
            let _ = self.tx.try_send(Event::Invalid);
            return;
        };
        if self.latest.lock().unwrap().replace(Box::new(vm)).is_none() {
            let _ = self.tx.try_send(Event::View);
        }
    }
    fn on_effect(&self, id: u64, bytes: &[u8]) {
        match app::Effect::decode(bytes) {
            Ok(effect)
                if !cfg!(test) && matches!(effect.ef, Some(app::effect::Ef::SendDiagnostic(_))) => {
            }
            Ok(effect) => {
                let _ = self.tx.try_send(Event::Effect(id, Box::new(effect)));
            }
            Err(_) => {
                let _ = self.tx.try_send(Event::Invalid);
            }
        }
    }
}

#[derive(Clone, Copy)]
pub enum Fault {
    Directory,
    InUse,
    Daemon,
    Protocol,
}

pub struct Connection {
    pub alerts: desktop_alerts::Preference,
    pub language: muster_app_core::desktop_language::Preference,
    core: Option<AppCore>,
    _lock: File,
    callbacks: Arc<Callbacks>,
}
impl Connection {
    pub fn open() -> Result<(Self, Receiver<Event>), Fault> {
        let state = muster_paths::state_dir().ok_or(Fault::Directory)?;
        Self::connect(
            muster_paths::socket_path(&state),
            state.join("gpui-desktop"),
        )
    }

    fn connect(path: PathBuf, dir: PathBuf) -> Result<(Self, Receiver<Event>), Fault> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
            if !path.exists() {
                return Err(Fault::Daemon);
            }
            std::fs::DirBuilder::new()
                .mode(0o700)
                .create(&dir)
                .or_else(|e| {
                    if e.kind() == std::io::ErrorKind::AlreadyExists && dir.is_dir() {
                        Ok(())
                    } else {
                        Err(e)
                    }
                })
                .map_err(|_| Fault::Directory)?;
            let meta = dir.symlink_metadata().map_err(|_| Fault::Directory)?;
            if !meta.is_dir() || meta.permissions().mode() & 0o077 != 0 {
                return Err(Fault::Directory);
            }
        }
        #[cfg(windows)]
        muster_local::create_private_directory(&dir).map_err(|_| Fault::Directory)?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("viewer.lock"))
            .map_err(|_| Fault::Directory)?;
        lock.try_lock().map_err(|_| Fault::InUse)?;
        let (tx, rx) = async_channel::unbounded();
        let callbacks = Arc::new(Callbacks {
            // Share the installed client's opt-in, never its view cache.
            #[cfg(any(target_os = "macos", windows))]
            desktop_dir: dir.parent().ok_or(Fault::Directory)?.to_path_buf(),
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            video: Default::default(),
            tx,
            latest: Mutex::default(),
        });
        let alerts = desktop_alerts::Preference::load(&dir);
        let language = muster_app_core::desktop_language::Preference::load(&dir);
        let config = AppConfig {
            dir,
            mode: Mode::Socket { path },
            allow_loopback: false,
        };
        let core = AppCore::new(config, callbacks.clone()).map_err(|_| Fault::Daemon)?;
        Ok((
            Self {
                alerts,
                language,
                core: Some(core),
                _lock: lock,
                callbacks,
            },
            rx,
        ))
    }

    #[cfg(target_os = "macos")]
    pub fn decoder(&self) -> *mut std::ffi::c_void {
        self.callbacks.video.ptr()
    }
    #[cfg(target_os = "linux")]
    pub fn take_frame(&self, session: u64) -> Option<linux_video::Frame> {
        self.callbacks.video.take(session)
    }

    pub fn core(&self) -> &AppCore {
        self.core.as_ref().unwrap()
    }
    pub fn take_view(&self) -> Option<Box<app::ViewModel>> {
        self.callbacks.latest.lock().unwrap().take()
    }
    pub fn closed(&self) -> bool {
        self.core().backend().local().is_closed()
    }
    pub fn answer(&self, id: u64, error: Option<&str>) {
        self.core().effect_result(
            id,
            app::EffectResult {
                ok: error.is_none(),
                error: error.unwrap_or_default().to_string(),
                ..Default::default()
            },
        );
    }
}
impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(core) = self.core.take() {
            core.lifecycle(app::Lifecycle::Terminating);
            core.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn latest_snapshot_does_not_drop_effects() {
        let (tx, rx) = async_channel::unbounded();
        let shell = Callbacks {
            #[cfg(any(target_os = "macos", windows))]
            desktop_dir: PathBuf::default(),
            #[cfg(any(target_os = "macos", target_os = "linux"))]
            video: Default::default(),
            tx,
            latest: Mutex::default(),
        };
        for i in 1..=100 {
            shell.on_view(
                &app::ViewModel {
                    selected_device: i.to_string(),
                    ..Default::default()
                }
                .encode_to_vec(),
            );
            if i == 10 {
                shell.on_effect(3, &app::Effect::default().encode_to_vec());
            }
        }
        assert!(matches!(rx.try_recv(), Ok(Event::View)));
        assert_eq!(
            shell.latest.lock().unwrap().take().unwrap().selected_device,
            "100"
        );
        assert!(matches!(rx.try_recv(), Ok(Event::Effect(3, _))));
        assert!(rx.is_empty());
    }

    #[test]
    #[ignore = "reads the running local musterd through its normal desktop socket"]
    fn installed_daemon_projects_device_and_catalog() {
        use std::time::{Duration, Instant};
        let (client, events) =
            Connection::open().unwrap_or_else(|_| panic!("desktop IPC unavailable"));
        let deadline = Instant::now() + Duration::from_secs(35);
        let mut basics = false;
        while Instant::now() < deadline {
            match events.try_recv() {
                Ok(Event::View) => {
                    let vm = client.take_view().unwrap();
                    if vm.self_.is_some() && vm.network.is_some() {
                        if !basics {
                            println!("Received device and network projections");
                            basics = true;
                        }
                        // A cold subscription can publish the section heading
                        // before any host returns its sessions.
                        if let Some(list) = vm
                            .agents
                            .filter(|a| !a.sections.is_empty() && !a.sessions.is_empty())
                        {
                            println!(
                                "Projected {} sections, {} sessions",
                                list.sections.len(),
                                list.sessions.len()
                            );
                            return;
                        }
                    }
                }
                Ok(Event::Effect(id, _)) => client.answer(id, Some("unsupported")),
                Ok(Event::Alert(_)) => {}
                Ok(Event::Invalid) => panic!("invalid projection"),
                Err(_) => std::thread::sleep(Duration::from_millis(25)),
            }
        }
        panic!("No nonempty catalog, device and network received: {basics}");
    }
}

#[cfg(all(test, unix))]
mod transport;
