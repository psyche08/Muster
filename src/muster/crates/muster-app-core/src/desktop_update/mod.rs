//! Shared desktop updater. Velopack owns bundle replacement on macOS and
//! Windows Installer applies verified MSI major upgrades (ADR
//! 0021); Muster owns network policy, signed-feed validation, downgrade
//! policy and UI state.
pub mod auto;
#[cfg(target_os = "macos")]
mod background;
#[cfg(test)]
mod gpui_tests;
pub mod msi;
mod product;
use muster_i18n::t;
use p256::{
    ecdsa::{Signature, VerifyingKey, signature::Verifier},
    pkcs8::DecodePublicKey,
};
pub use product::{Product, gpui_version, startup_gpui};
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, path::Path, sync::mpsc::Sender, time::Duration};
use velopack::{
    locator::{LocationContext, auto_locate_app_manifest},
    sources::UpdateSource,
    *,
};

const OTA_HOST: &str = env!("MUSTER_OTA_HOST");
const MAX_PACKAGE: u64 = 1024 * 1024 * 1024;
const PUBLIC_KEY: &str = include_str!("release-public.pem");
/// Signs test versions for Windows PCs whose administrator allows them (ADR
/// 0021). An empty file means that this build has no test channel.
const TEST_PUBLIC_KEY: &str = include_str!("test-public.pem");

pub(crate) fn gpui_unavailable() -> Option<&'static str> {
    if gpui_version().is_none() {
        Some("unpackaged")
    } else if OTA_HOST.is_empty() {
        Some("unconfigured")
    } else {
        None
    }
}

pub fn startup() {
    // Installation hooks run before creating windows/runtime on Windows.
    // Never auto-apply a cached package without revalidating its signed feed.
    VelopackApp::build().set_auto_apply_on_startup(false).run();
}

/// Opaque local-daemon fence. Swift receives only the subsequent lifecycle
/// effect; it cannot infer permission to stop the daemon from UI state.
pub struct Lease {
    call: Option<muster_rpc::Call>,
}

/// Why no lease was granted. Either way the daemon keeps running.
#[derive(Debug)]
pub enum LeaseError {
    /// An unattended request found work in progress (a CLI turn, a remote
    /// desktop); the next tick asks again (ADR 0021). Not an error to show.
    Busy(String),
    Failed(String),
}

impl Lease {
    /// `unattended` asks the daemon to refuse while work is in progress
    /// instead of interrupting it; the Settings button leaves it false.
    pub async fn acquire(client: muster_rpc::Client, unattended: bool) -> Result<Self, LeaseError> {
        use muster_proto::v1::{self, event::Ev, request::Req};
        let call = client
            .start(Req::DesktopUpdateLease(v1::DesktopUpdateLeaseRequest {
                unattended,
            }))
            .await
            .map_err(|e| LeaseError::Failed(e.to_string()))?;
        let mut lease = Self { call: Some(call) };
        let event = tokio::time::timeout(
            Duration::from_secs(22),
            lease.call.as_mut().unwrap().events.recv(),
        )
        .await
        .map_err(|_| LeaseError::Failed(t!(desktop_update::LEASE_TIMEOUT)))?;
        match event {
            Some(Ev::DesktopUpdateReady(_)) => Ok(lease),
            Some(_) => Err(LeaseError::Failed(t!(desktop_update::LEASE_INVALID))),
            None => match lease.call.take().unwrap().finish().await {
                Err(muster_rpc::Error::Remote {
                    code: v1::error::Code::Busy,
                    message,
                    ..
                }) if unattended => Err(LeaseError::Busy(message)),
                Err(e) => Err(LeaseError::Failed(t!(
                    desktop_update::LEASE_FAILED,
                    error = e
                ))),
                Ok(_) => Err(LeaseError::Failed(t!(desktop_update::LEASE_UNSUPPORTED))),
            },
        }
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(call) = self.call.take()
            && let Ok(runtime) = tokio::runtime::Handle::try_current()
        {
            runtime.spawn(async move {
                call.cancel().await;
            });
        }
    }
}

/// An update found by [`check`]: a Velopack release, or a Windows Installer
/// package for an MSI installation. Both keep their source and checksums
/// inside Rust; the shell sees only the version.
pub enum Candidate {
    Velopack {
        product: Product,
        manager: UpdateManager,
        update: Box<UpdateInfo>,
    },
    Msi(msi::Candidate),
}
pub enum Prepared {
    Velopack {
        product: Product,
        manager: UpdateManager,
        update: Box<UpdateInfo>,
    },
    Msi(msi::Prepared),
}
impl Candidate {
    pub fn version(&self) -> String {
        match self {
            Self::Velopack { update, .. } => update.TargetFullRelease.Version.clone(),
            Self::Msi(candidate) => candidate.version(),
        }
    }
    pub fn download(self) -> Result<Prepared, String> {
        match self {
            Self::Velopack {
                product,
                manager,
                update,
            } => {
                manager
                    .download_updates(&update, None)
                    .map_err(|e| e.to_string())?;
                // SDK skips verification when a file already exists. Always verify it.
                verify_cached(product, &update.TargetFullRelease)?;
                Ok(Prepared::Velopack {
                    product,
                    manager,
                    update,
                })
            }
            Self::Msi(candidate) => candidate.download().map(Prepared::Msi),
        }
    }
}
impl Prepared {
    /// What was downloaded, which can be older than what the check found.
    pub fn version(&self) -> String {
        match self {
            Self::Velopack { update, .. } => update.TargetFullRelease.Version.clone(),
            Self::Msi(prepared) => prepared.version(),
        }
    }
    /// Starts the relauncher (Velopack's, or the Windows Installer waiter).
    /// The shell then shuts down cleanly.
    pub fn apply(&self, _foreground: bool) -> Result<(), String> {
        match self {
            Self::Velopack {
                product,
                manager,
                update,
            } => {
                let _locator = verify_cached(*product, &update.TargetFullRelease)?;
                let menu_bar = *product == Product::Gpui
                    && cfg!(target_os = "macos")
                    && std::env::args_os().any(|arg| arg == "--menu-bar");
                #[cfg(target_os = "macos")]
                if !_foreground {
                    return background::install(
                        &_locator,
                        &update.TargetFullRelease.FileName,
                        *product,
                        menu_bar,
                    );
                }
                manager
                    .wait_exit_then_apply_updates(
                        update.as_ref(),
                        false,
                        true,
                        std::iter::once("--muster-updated").chain(menu_bar.then_some("--menu-bar")),
                    )
                    .map_err(|e| e.to_string())
            }
            Self::Msi(prepared) => prepared.apply(),
        }
    }
}
/// `attended`: the person pressed Check, rather than the hourly schedule.
pub fn check(attended: bool) -> Result<Option<Candidate>, String> {
    check_product(Product::Muster, attended)
}
pub(crate) fn check_product(product: Product, attended: bool) -> Result<Option<Candidate>, String> {
    // An MSI installation is serviced only through MusterUpdate; the
    // Velopack feed would replace files Windows Installer owns.
    if product == Product::Muster
        && let Some(installed) = msi::installed()?
    {
        return msi::check(installed, attended).map(|found| found.map(Candidate::Msi));
    }
    if product == Product::Gpui {
        product::gpui_locator().map_err(|_| t!(desktop_update::INVALID_CHANNEL))?;
    }
    let manager = UpdateManager::new(
        SignedDohSource(product),
        Some(UpdateOptions {
            AllowVersionDowngrade: false,
            MaximumDeltasBeforeFallback: -1,
            ..Default::default()
        }),
        None,
    )
    .map_err(|e| t!(desktop_update::NOT_UPDATABLE, error = e))?;
    match manager.check_for_updates().map_err(|e| e.to_string())? {
        UpdateCheck::UpdateAvailable(update) => Ok(Some(Candidate::Velopack {
            product,
            manager,
            update,
        })),
        UpdateCheck::NoUpdateAvailable => Ok(None),
        UpdateCheck::RemoteIsEmpty => Err(t!(desktop_update::NO_RELEASE)),
    }
}
/// Whether this PC takes test versions; absent where Settings does not offer
/// the choice, which is everywhere but on a Windows Installer installation.
pub fn test_updates() -> Option<bool> {
    #[cfg(windows)]
    return msi::test_updates::state();
    #[cfg(not(windows))]
    None
}
/// The same choice read again on a PC that offers it; absent when it cannot be
/// read.
pub fn test_updates_allowed() -> Option<bool> {
    #[cfg(windows)]
    return msi::test_updates::allowed();
    #[cfg(not(windows))]
    None
}
/// Changes that choice and returns the state afterwards. Blocks while Windows
/// asks for an administrator's approval; declining it changes nothing.
pub fn set_test_updates(on: bool) -> Result<bool, String> {
    #[cfg(windows)]
    return msi::test_updates::request(on).map_err(|e| e.to_string());
    #[cfg(not(windows))]
    Err(format!("no test versions here: {on}"))
}
fn verify_cached(
    product: Product,
    asset: &VelopackAsset,
) -> Result<velopack::locator::VelopackLocator, String> {
    validate_asset(product, asset).map_err(|e| e.to_string())?;
    let locator = match product {
        Product::Muster => auto_locate_app_manifest(LocationContext::FromCurrentExe),
        Product::Gpui => product::gpui_locator(),
    }
    .map_err(|e| e.to_string())?;
    verify_file(&locator.get_packages_dir().join(&asset.FileName), asset)
        .map_err(|e| e.to_string())?;
    Ok(locator)
}
fn verify_file(path: &Path, asset: &VelopackAsset) -> Result<(), Error> {
    verify_digest(path, asset.Size, &asset.SHA256)
}
/// The exact size and SHA-256 a signed feed declared for a file.
fn verify_digest(path: &Path, size: u64, sha256: &str) -> Result<(), Error> {
    let mut file = File::open(path)?;
    if file.metadata()?.len() != size {
        return Err(Error::Other(t!(desktop_update::SIZE_MISMATCH)));
    }
    let mut hash = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
    }
    if hex::encode(hash.finalize()).eq_ignore_ascii_case(sha256) {
        Ok(())
    } else {
        Err(Error::Other(t!(desktop_update::CHECKSUM_MISMATCH)))
    }
}
fn safe_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 180
        && !name.starts_with('.')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn validate_asset(product: Product, asset: &VelopackAsset) -> Result<(), Error> {
    if asset.PackageId != product.id()
        || product == Product::Gpui
            && asset.FileName
                != format!(
                    "{}-{}-{}-full.nupkg",
                    product.id(),
                    asset.Version,
                    product.channel()
                )
        || !safe_name(&asset.FileName)
        || !asset.FileName.ends_with("-full.nupkg")
        || asset.Type != "Full"
        || asset.Size == 0
        || asset.Size > MAX_PACKAGE
        || asset.SHA256.len() != 64
        || !asset.SHA256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(Error::Other(t!(desktop_update::INVALID_PACKAGE)));
    }
    Ok(())
}
/// P-256/SHA-256 over `UTF8(name) + LF + bytes`: binding the file name
/// keeps one channel's signed feed from being served as another's.
fn verify_signature(name: &str, bytes: &[u8], signature: &[u8], key: &str) -> Result<(), String> {
    let key = VerifyingKey::from_public_key_pem(key).map_err(|e| e.to_string())?;
    let signature = Signature::from_der(signature).map_err(|e| e.to_string())?;
    key.verify(&[name.as_bytes(), b"\n", bytes].concat(), &signature)
        .map_err(|_| t!(desktop_update::INVALID_SIGNATURE))
}
fn verify_feed(
    product: Product,
    name: &str,
    bytes: &[u8],
    signature: &[u8],
    key: &str,
) -> Result<VelopackAssetFeed, Error> {
    if product == Product::Gpui && name != format!("releases.{}.json", product.channel()) {
        return Err(Error::Other(t!(desktop_update::INVALID_CHANNEL)));
    }
    verify_signature(name, bytes, signature, key).map_err(Error::Other)?;
    let feed: VelopackAssetFeed = serde_json::from_slice(bytes)?;
    for asset in &feed.Assets {
        validate_asset(product, asset)?;
    }
    Ok(feed)
}
struct NoSystemDns;
impl reqwest::dns::Resolve for NoSystemDns {
    fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async { Err(std::io::Error::other("system DNS disabled").into()) })
    }
}
struct SignedDohSource(Product);
impl UpdateSource for SignedDohSource {
    fn get_release_feed(
        &self,
        channel: &str,
        manifest: &bundle::Manifest,
        _: &str,
    ) -> Result<VelopackAssetFeed, Error> {
        if channel != self.0.channel() || !self.0.matches_manifest(manifest) {
            return Err(Error::Other(t!(desktop_update::INVALID_CHANNEL)));
        }
        let name = format!("releases.{channel}.json");
        let rt = runtime()?;
        rt.block_on(async {
            let feed = fetch(&name, 1024 * 1024).await?;
            let sig = fetch(&format!("{name}.sig"), 256).await?;
            verify_feed(self.0, &name, &feed, &sig, PUBLIC_KEY)
        })
    }
    fn download_release_entry(
        &self,
        asset: &VelopackAsset,
        path: &Path,
        _: Option<Sender<i16>>,
    ) -> Result<(), Error> {
        validate_asset(self.0, asset)?;
        runtime()?.block_on(async {
            download_to(&asset.FileName, path, asset.Size).await?;
            verify_file(path, asset)
        })
    }
}
/// Streams a published file to `path`, refusing more than `limit` bytes.
/// The caller verifies the digest.
async fn download_to(name: &str, path: &Path, limit: u64) -> Result<(), Error> {
    use std::io::Write;
    let mut response = request(name).await?;
    let mut file = File::create(path)?;
    let mut size = 0u64;
    while let Some(chunk) = response.chunk().await.map_err(net_error)? {
        size += chunk.len() as u64;
        if size > limit {
            return Err(Error::Other(t!(desktop_update::PACKAGE_TOO_LARGE)));
        }
        file.write_all(&chunk)?;
    }
    file.sync_all()?;
    Ok(())
}
fn runtime() -> Result<tokio::runtime::Runtime, Error> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(Error::Io)
}
fn net_error(e: impl std::fmt::Display) -> Error {
    Error::Other(e.to_string())
}
async fn request(name: &str) -> Result<reqwest::Response, Error> {
    if !safe_name(name) {
        return Err(Error::Other(t!(desktop_update::INVALID_FILE_NAME)));
    }
    if OTA_HOST.is_empty() {
        return Err(Error::Other(t!(desktop_update::INVALID_CHANNEL)));
    }
    let addresses = muster_net::doh::resolve(OTA_HOST, 8443)
        .await
        .map_err(net_error)?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .https_only(true)
        .dns_resolver(std::sync::Arc::new(NoSystemDns))
        .resolve_to_addrs(OTA_HOST, &addresses)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(net_error)?;
    let response = client
        .get(format!("https://{OTA_HOST}:8443/muster/desktop/{name}"))
        .send()
        .await
        .map_err(net_error)?;
    check_response_status(name, response.status())?;
    Ok(response)
}

fn check_response_status(name: &str, status: reqwest::StatusCode) -> Result<(), Error> {
    if status == reqwest::StatusCode::OK {
        return Ok(());
    }
    // A missing experimental index cannot prove the installed version is current.
    // Preserve the server error for missing signatures and package payloads.
    if status == reqwest::StatusCode::NOT_FOUND
        && name == format!("releases.{}.json", Product::Gpui.channel())
    {
        return Err(Error::Other(t!(desktop_update::GPUI_FEED_MISSING)));
    }
    Err(Error::Other(t!(
        desktop_update::SERVER_STATUS,
        status = status
    )))
}

async fn fetch(name: &str, limit: usize) -> Result<Vec<u8>, Error> {
    let mut response = request(name).await?;
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(net_error)? {
        if data.len() + chunk.len() > limit {
            return Err(Error::Other(t!(desktop_update::FEED_TOO_LARGE)));
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}
#[cfg(test)]
mod tests {
    use super::*;
    use p256::{
        ecdsa::{SigningKey, signature::Signer},
        pkcs8::EncodePublicKey,
    };
    struct LeaseServer {
        ready: bool,
        /// Work is in progress: an unattended request is refused as busy.
        busy: bool,
        released: std::sync::Arc<tokio::sync::Notify>,
    }
    impl muster_rpc::Handler for LeaseServer {
        fn call(
            &self,
            _: muster_rpc::Context,
            request: muster_proto::v1::request::Req,
            events: muster_rpc::EventSink,
        ) -> muster_rpc::HandlerFuture<'_> {
            Box::pin(async move {
                use muster_proto::v1::{self, request::Req, response::Resp};
                let Req::DesktopUpdateLease(request) = request else {
                    panic!("unexpected request");
                };
                if self.busy && request.unattended {
                    return Resp::Error(v1::Error {
                        code: v1::error::Code::Busy as i32,
                        message: "a CLI turn is running".into(),
                        text: None,
                    });
                }
                if !self.ready {
                    return Resp::Error(v1::Error {
                        code: v1::error::Code::Conflict as i32,
                        message: "protection still pending".into(),
                        text: None,
                    });
                }
                events
                    .send(v1::event::Ev::DesktopUpdateReady(v1::Ack {}))
                    .await
                    .unwrap();
                events.cancelled().cancelled().await;
                self.released.notify_one();
                Resp::Ack(v1::Ack {})
            })
        }
    }
    #[tokio::test]
    async fn lease_requires_daemon_ack_and_stays_held_until_dropped() {
        for ready in [false, true] {
            let released = std::sync::Arc::new(tokio::sync::Notify::new());
            let (a, b) = tokio::io::duplex(4096);
            let server = tokio::spawn(muster_rpc::serve(
                b,
                muster_rpc::Principal::Local,
                std::sync::Arc::new(LeaseServer {
                    ready,
                    busy: false,
                    released: released.clone(),
                }),
            ));
            let client = muster_rpc::Client::new(a);
            let result = Lease::acquire(client.clone(), false).await;
            assert_eq!(result.is_ok(), ready);
            if ready {
                assert!(
                    tokio::time::timeout(Duration::from_millis(30), released.notified())
                        .await
                        .is_err()
                );
                drop(result);
                tokio::time::timeout(Duration::from_secs(1), released.notified())
                    .await
                    .unwrap();
            }
            client.close();
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn an_unattended_lease_is_deferred_while_work_is_in_progress() {
        let (a, b) = tokio::io::duplex(4096);
        let released = std::sync::Arc::new(tokio::sync::Notify::new());
        let server = tokio::spawn(muster_rpc::serve(
            b,
            muster_rpc::Principal::Local,
            std::sync::Arc::new(LeaseServer {
                ready: true,
                busy: true,
                released: released.clone(),
            }),
        ));
        let client = muster_rpc::Client::new(a);
        // The unattended updater waits for the work to finish ...
        let deferred = Lease::acquire(client.clone(), true).await;
        assert!(matches!(deferred, Err(LeaseError::Busy(ref m)) if m.contains("CLI turn")));
        // ... while the Settings button is not refused for it.
        let attended = Lease::acquire(client.clone(), false).await;
        assert!(attended.is_ok());
        drop(attended);
        tokio::time::timeout(Duration::from_secs(1), released.notified())
            .await
            .unwrap();
        client.close();
        server.await.unwrap();
    }

    #[test]
    fn rejects_tampered_feed_and_invalid_paths() {
        let key = SigningKey::from_slice(&[7; 32]).unwrap();
        let pem = key
            .verifying_key()
            .to_public_key_pem(Default::default())
            .unwrap();
        let feed = br#"{"Assets":[]}"#;
        let signature: Signature =
            key.sign(&[b"releases.osx-arm64.json\n".as_slice(), feed].concat());
        assert!(
            verify_feed(
                Product::Muster,
                "releases.osx-arm64.json",
                feed,
                signature.to_der().as_bytes(),
                &pem
            )
            .is_ok()
        );
        assert!(
            verify_feed(
                Product::Muster,
                "releases.osx-arm64.json",
                b"{}",
                signature.to_der().as_bytes(),
                &pem
            )
            .is_err()
        );
        for name in [
            "../evil",
            "/tmp/evil",
            "a%2fb",
            "https://evil",
            "..",
            "a\\b",
        ] {
            assert!(!safe_name(name));
        }
    }
    #[test]
    #[ignore = "downloads the signed public release through DoH"]
    fn published_release_download_verifies() {
        let feed_name = format!("releases.{}.json", Product::Muster.channel());
        let feed = runtime().unwrap().block_on(async {
            let bytes = fetch(&feed_name, 1024 * 1024).await.unwrap();
            let signature = fetch(&format!("{feed_name}.sig"), 256).await.unwrap();
            verify_feed(Product::Muster, &feed_name, &bytes, &signature, PUBLIC_KEY).unwrap()
        });
        let asset = feed.Assets.first().expect("published package");
        let package = tempfile::NamedTempFile::new().unwrap();
        SignedDohSource(Product::Muster)
            .download_release_entry(asset, package.path(), None)
            .unwrap();
        verify_file(package.path(), asset).unwrap();
        println!(
            "verified public signed package {} ({} bytes)",
            asset.FileName, asset.Size
        );
    }
    #[test]
    fn cached_package_is_rechecked() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), b"abc").unwrap();
        let asset = VelopackAsset {
            PackageId: "Muster".into(),
            Type: "Full".into(),
            FileName: "Muster-1.0.1-full.nupkg".into(),
            Size: 3,
            SHA256: hex::encode(Sha256::digest(b"abc")),
            ..Default::default()
        };
        assert!(validate_asset(Product::Muster, &asset).is_ok());
        assert!(verify_file(file.path(), &asset).is_ok());
        std::fs::write(file.path(), b"abd").unwrap();
        assert!(verify_file(file.path(), &asset).is_err());
    }
}
