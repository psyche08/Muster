//! Device key backends: the Secure Enclave on macOS (through the SepSign
//! Swift static library in src/native/apple/MusterMacShim, behind the `sep`
//! feature), the TPM on Windows and Linux, a stored software key elsewhere.
//! Linux and Windows have no fallback: without a TPM the daemon does not
//! start (ADR 0003), except in a test build (`linux-soft-key`,
//! `windows-soft-key`). Which one musterd uses is decided here, not in musterd. An identity already in the store is kept
//! whatever the build: the roster names this device by it, and a build
//! with the feature must not silently become a different device.

use std::sync::Arc;

#[cfg(any(all(target_os = "macos", feature = "sep"), tpm_only))]
use muster_core::HwSigner;
use muster_core::SharedSigner;
#[cfg(not(any(windows_tpm, tpm_only)))]
use muster_core::SoftSigner;
use muster_store::Store;
// A test build (`linux-soft-key`) keeps the dependency but not its use.
#[cfg(all(target_os = "linux", not(target_env = "ohos"), not(tpm_only)))]
use muster_linux_tpm as _;

/// Whether every daemon of this Windows user signs with the one TPM key, and
/// so has to own it alone. A test build keeps a key in each store instead.
#[cfg(windows)]
pub const SHARED_DEVICE_KEY: bool = cfg!(windows_tpm);

/// The best signer this machine offers, created on first use and kept in
/// the store (the SEP blob is useless off this machine; the software key
/// is development only).
#[cfg(windows_tpm)]
pub fn device_signer(_: &Store) -> anyhow::Result<SharedSigner> {
    Ok(Arc::new(muster_windows_tpm::Tpm::open()?))
}

#[cfg(windows)]
pub fn existing_device_signer(id: muster_core::DeviceId) -> anyhow::Result<SharedSigner> {
    Ok(Arc::new(muster_windows_tpm::Tpm::open_existing(id)?))
}

#[cfg(tpm_only)]
static SERVICE_TPM: std::sync::Mutex<Option<muster_linux_tpm::CharDevice>> =
    std::sync::Mutex::new(None);

/// Run once at process entry, before worker threads or child processes.
/// An ordinary invocation without a packaged service keeps direct TPM access.
#[cfg(all(target_os = "linux", not(target_env = "ohos")))]
pub fn prepare_linux_service() -> anyhow::Result<()> {
    // SAFETY: prctl with these scalar arguments accesses no user memory.
    // Keep NET_ADMIN effective here for TUN, but never across an exec.
    if unsafe {
        libc::prctl(
            libc::PR_CAP_AMBIENT,
            libc::PR_CAP_AMBIENT_CLEAR_ALL,
            0,
            0,
            0,
        )
    } < 0
    {
        return Err(std::io::Error::last_os_error().into());
    }
    let Some(owner) = std::env::var_os("MUSTER_SERVICE_UID") else {
        return Ok(());
    };
    // SAFETY: geteuid takes no arguments.
    let uid = unsafe { libc::geteuid() };
    anyhow::ensure!(
        uid != 0 && owner == uid.to_string().as_str(),
        "Muster service account mismatch"
    );
    #[cfg(not(tpm_only))]
    anyhow::bail!("the installed Linux service requires a production TPM build");
    #[cfg(tpm_only)]
    {
        use std::os::fd::FromRawFd;
        anyhow::ensure!(
            std::env::var("LISTEN_PID").ok().as_deref() == Some(&std::process::id().to_string())
                && std::env::var("LISTEN_FDS").as_deref() == Ok("1")
                && std::env::var("LISTEN_FDNAMES").as_deref() == Ok("muster-tpm"),
            "expected exactly one systemd OpenFile named muster-tpm"
        );
        const SD_LISTEN_FDS_START: i32 = 3;
        // SAFETY: fcntl checks this inherited descriptor and prevents exec inheritance.
        if unsafe { libc::fcntl(SD_LISTEN_FDS_START, libc::F_SETFD, libc::FD_CLOEXEC) } < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        // Duplicate to acquire an independently owned file even if the
        // activation environment was supplied by an ordinary caller.
        // SAFETY: F_DUPFD_CLOEXEC returns a fresh descriptor on success.
        let fd = unsafe { libc::fcntl(SD_LISTEN_FDS_START, libc::F_DUPFD_CLOEXEC, 4) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        // SAFETY: this fresh descriptor has a single owner.
        let file = unsafe { std::fs::File::from_raw_fd(fd) };
        *SERVICE_TPM.lock().unwrap() = Some(muster_linux_tpm::CharDevice::from_service(file)?);
        Ok(())
    }
}

/// The TPM's device key, and nothing else (ADR 0003). The store remembers
/// which key this device paired with, so a TPM whose owner hierarchy was
/// cleared (a new key) stops the daemon instead of silently becoming another
/// device. A store made with a software key is refused rather than kept.
#[cfg(tpm_only)]
pub fn device_signer(store: &Store) -> anyhow::Result<SharedSigner> {
    if store.meta("identity.soft")?.is_some() {
        anyhow::bail!(
            "this state directory holds a software device key, and Muster on Linux \
             requires the TPM: remove this device from the network, move the state \
             directory aside and pair again"
        );
    }
    let tpm = match SERVICE_TPM.lock().unwrap().take() {
        Some(device) => muster_linux_tpm::Tpm::with_transport(Box::new(device))?,
        None => muster_linux_tpm::Tpm::open()?,
    };
    let id = tpm.public_key().device_id();
    match store.meta("identity.tpm")? {
        Some(paired) if paired != id.0 => anyhow::bail!(
            "the TPM's device key {} is not the key this device paired with: the TPM's \
             owner hierarchy was cleared or this state directory came from another \
             machine. Remove the old device from the network, move the state directory \
             aside and pair again",
            id.fingerprint()
        ),
        Some(_) => {}
        None => {
            store.set_meta("identity.tpm", &id.0)?;
            log::info!("new TPM identity {}", id.fingerprint());
        }
    }
    log::info!(
        "device key in the TPM (manufacturer {}), {}",
        tpm.manufacturer(),
        id.fingerprint()
    );
    Ok(Arc::new(tpm))
}

#[cfg(not(any(windows_tpm, tpm_only)))]
pub fn device_signer(store: &Store) -> anyhow::Result<SharedSigner> {
    #[cfg(all(target_os = "macos", feature = "sep"))]
    {
        if let Some(blob) = store.meta("identity.sep")? {
            return Ok(Arc::new(crate::macos::sep::SepSigner::from_blob(blob)));
        }
        if let Some(bytes) = store.meta("identity.soft")? {
            log::warn!("keeping the software identity this store was created with");
            return Ok(Arc::new(SoftSigner::from_bytes(&bytes)?));
        }
        match crate::macos::sep::SepSigner::create() {
            Ok(signer) => {
                store.set_meta("identity.sep", signer.blob())?;
                log::info!(
                    "new Secure Enclave identity {}",
                    signer.public_key().device_id().fingerprint()
                );
                return Ok(Arc::new(signer));
            }
            Err(error) => log::warn!("Secure Enclave unavailable ({error}); using a software key"),
        }
    }
    #[cfg(all(target_os = "macos", not(feature = "sep")))]
    log::warn!("built without the `sep` feature: using a software key, not the Secure Enclave");
    if let Some(bytes) = store.meta("identity.soft")? {
        return Ok(Arc::new(SoftSigner::from_bytes(&bytes)?));
    }
    let signer = SoftSigner::generate();
    store.set_meta("identity.soft", &signer.to_bytes())?;
    Ok(Arc::new(signer))
}
