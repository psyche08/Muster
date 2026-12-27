//! Demand-start LocalSystem service. SCM accepts only an operation, an
//! expected release digest and (for apply) a receipt correlation token.
//! Neither the caller nor its profile supplies files to a privileged process.
use super::{Channel, Installed, Package, accepted, cached_feed, os, select, test_updates};
use std::{
    ffi::c_void,
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    ptr::null,
    time::{Duration, Instant},
};
use windows_sys::{Win32::System::Services::*, core::w};

const NAME: *const u16 = w!("MusterUpdate");
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

struct Handle(SC_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseServiceHandle(self.0);
        }
    }
}

fn open_service() -> io::Result<Handle> {
    let manager = Handle(unsafe { OpenSCManagerW(null(), null(), SC_MANAGER_CONNECT) });
    if manager.0.is_null() {
        return Err(io::Error::last_os_error());
    }
    let service =
        Handle(unsafe { OpenServiceW(manager.0, NAME, SERVICE_START | SERVICE_QUERY_STATUS) });
    if service.0.is_null() {
        return Err(io::Error::last_os_error());
    }
    Ok(service)
}

pub(super) fn stage(sha: &str) -> io::Result<()> {
    let service = open_service()?;
    let digest: Vec<_> = sha.encode_utf16().chain(Some(0)).collect();
    let args = [w!("stage"), digest.as_ptr()];
    if unsafe { StartServiceW(service.0, 2, args.as_ptr()) } == 0 {
        return Err(io::Error::last_os_error());
    }
    wait_stopped(&service, Duration::from_secs(900))
}

fn wait_stopped(service: &Handle, timeout: Duration) -> io::Result<()> {
    let start = Instant::now();
    while start.elapsed() < timeout {
        let mut status = SERVICE_STATUS::default();
        if unsafe { QueryServiceStatus(service.0, &mut status) } == 0 {
            return Err(io::Error::last_os_error());
        }
        if status.dwCurrentState == SERVICE_STOPPED {
            return if status.dwWin32ExitCode == 0 {
                Ok(())
            } else {
                Err(io::Error::from_raw_os_error(status.dwWin32ExitCode as i32))
            };
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Err(io::ErrorKind::TimedOut.into())
}

fn token(s: &str, len: usize) -> bool {
    s.len() == len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn package(bytes: &[u8], installed: &Installed, expected: &str) -> Result<Package> {
    let selected = select(bytes, installed.version)?.ok_or("no upgrade")?;
    if selected.sha256 != expected {
        return Err("release changed".into());
    }
    Ok(selected)
}

fn registration(worker: bool) -> Result<Installed> {
    let installed = os::registration()?.ok_or("no machine installation")?;
    let dir = installed.app.parent().ok_or("invalid app component")?;
    let cache = installed.cache();
    let expected = if worker {
        cache.join("worker.exe")
    } else {
        dir.join("muster-update.exe")
    };
    if !std::env::current_exe()?
        .as_os_str()
        .eq_ignore_ascii_case(expected.as_os_str())
    {
        return Err("unexpected update executable".into());
    }
    // WiX creates this directory with a protected DACL. Never follow a
    // junction or create a replacement directory with inherited permissions.
    for parent in cache.ancestors() {
        if fs::symlink_metadata(parent)?.file_attributes() & 0x400 != 0 {
            return Err("unexpected reparse point".into());
        }
    }
    Ok(installed)
}

/// A feed this PC accepts that offers the requested release, with its
/// signature. The caller's digest only chooses among them.
fn offered(
    installed: &Installed,
    sha: &str,
    channels: &[Channel],
    fetch: impl Fn(&Channel) -> std::result::Result<(Vec<u8>, Vec<u8>), String>,
) -> Result<(Package, Vec<u8>, Vec<u8>)> {
    let mut result = Err("no update channel".into());
    for channel in channels {
        result = fetch(channel)
            .map_err(Into::into)
            .and_then(|(bytes, signature)| {
                Ok((package(&bytes, installed, sha)?, bytes, signature))
            });
        if result.is_ok() {
            break;
        }
    }
    result
}

fn download(installed: &Installed, sha: &str) -> Result<()> {
    let (selected, bytes, signature) = offered(installed, sha, &accepted(), |c| c.fetch())?;
    let cache = installed.cache();
    let path = cache.join("release.msi");
    if super::super::verify_digest(&path, selected.size, sha).is_err() {
        let partial = cache.join("release.partial");
        super::super::runtime()?.block_on(super::super::download_to(
            &selected.file,
            &partial,
            selected.size,
        ))?;
        super::super::verify_digest(&partial, selected.size, sha)?;
        fs::rename(partial, &path)?;
    }
    fs::write(cache.join("feed.json"), bytes)?;
    fs::write(cache.join("feed.sig"), signature)?;
    Ok(())
}

/// The staged release, if a channel that this PC accepts now signed it.
fn verify(installed: &Installed, sha: &str, channels: &[Channel]) -> Result<PathBuf> {
    let cache = installed.cache();
    let bytes = cached_feed(&cache, channels)?;
    let selected = package(&bytes, installed, sha)?;
    let path = cache.join("release.msi");
    super::super::verify_digest(&path, selected.size, sha)?;
    Ok(path)
}

fn lock(cache: &Path) -> Result<fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    Ok(fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .share_mode(0)
        .open(cache.join("update.lock"))?)
}

fn result(cache: &Path, id: &str, code: u32) -> io::Result<()> {
    let partial = cache.join("result.tmp");
    fs::write(&partial, format!("{id} {code}"))?;
    fs::rename(partial, cache.join("result"))
}

// The service must exit before MSI replaces its image. Run only our own
// copy from the protected cache, and revalidate after acquiring the lock.
fn worker(sha: &str, id: &str) -> Result<()> {
    let installed = registration(true)?;
    let cache = installed.cache();
    let start = Instant::now();
    let _lock = loop {
        match lock(&cache) {
            Ok(file) => break file,
            Err(e) if start.elapsed() >= Duration::from_secs(10) => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    let install = || -> Result<u32> {
        wait_stopped(&open_service()?, Duration::from_secs(30))?;
        let current = registration(true)?;
        let path = verify(&current, sha, &accepted())?;
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
        let mut buffer = [0u16; 1024];
        let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), buffer.len() as u32) } as usize;
        if len == 0 || len >= buffer.len() {
            return Err("invalid system directory".into());
        }
        let system = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..len]));
        let status = Command::new(system.join("msiexec.exe"))
            .current_dir(&system)
            .arg("/i")
            .arg(path)
            .args(["/qn", "/norestart", "/l*v"])
            .arg(cache.join("install.log"))
            .status()?;
        Ok(status.code().unwrap_or(1603) as u32)
    };
    result(&cache, id, install().unwrap_or(1603))?;
    Ok(())
}

fn request(args: &[String]) -> Result<()> {
    let installed = registration(false)?;
    let cache = installed.cache();
    let _lock = lock(&cache)?;
    match args {
        [op, sha] if op == "stage" && token(sha, 64) => download(&installed, sha),
        [op, sha, id] if op == "apply" && token(sha, 64) && token(id, 32) => {
            let launch = || -> Result<()> {
                fs::write(cache.join("result"), format!("{id} pending"))?;
                verify(&installed, sha, &accepted())?;
                let path = cache.join("worker.exe");
                fs::copy(std::env::current_exe()?, &path)?;
                Command::new(path)
                    .current_dir(&cache)
                    .args(["--apply", sha, id])
                    .spawn()?;
                Ok(())
            };
            if let Err(error) = launch() {
                result(&cache, id, 1603)?;
                return Err(error);
            }
            Ok(())
        }
        _ => Err("invalid update request".into()),
    }
}

unsafe extern "system" fn control(code: u32, _: u32, _: *mut c_void, _: *mut c_void) -> u32 {
    if code == SERVICE_CONTROL_INTERROGATE {
        0
    } else {
        120
    }
}

unsafe extern "system" fn service_main(argc: u32, argv: *mut *mut u16) {
    let handle = unsafe { RegisterServiceCtrlHandlerExW(NAME, Some(control), null()) };
    if handle.is_null() {
        return;
    }
    let report = |state, code| {
        let status = SERVICE_STATUS {
            dwServiceType: SERVICE_WIN32_OWN_PROCESS,
            dwCurrentState: state,
            dwWin32ExitCode: code,
            ..Default::default()
        };
        unsafe { SetServiceStatus(handle, &status) != 0 }
    };
    if !report(SERVICE_RUNNING, 0) {
        return;
    }
    let run = || -> Result<()> {
        if !(3..=4).contains(&argc) || argv.is_null() {
            return Err("invalid arguments".into());
        }
        let mut args = Vec::new();
        for i in 1..argc {
            let arg = unsafe { *argv.add(i as usize) };
            if arg.is_null() {
                return Err("missing argument".into());
            }
            let mut len = 0;
            while len <= 64 && unsafe { *arg.add(len) } != 0 {
                len += 1;
            }
            if len > 64 {
                return Err("long argument".into());
            }
            args.push(String::from_utf16(unsafe {
                std::slice::from_raw_parts(arg, len)
            })?);
        }
        request(&args)
    };
    report(SERVICE_STOPPED, if run().is_ok() { 0 } else { 13 });
}

pub fn run() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    match args.as_slice() {
        [op, sha, id] if op == "--apply" && token(sha, 64) && token(id, 32) => worker(sha, id),
        // Started elevated by the app after the administrator's approval.
        [op, on] if op == test_updates::OPTION && matches!(on.as_str(), "on" | "off") => {
            registration(false)?;
            Ok(test_updates::set(on == "on")?)
        }
        [] => {
            let table = [
                SERVICE_TABLE_ENTRYW {
                    lpServiceName: NAME.cast_mut(),
                    lpServiceProc: Some(service_main),
                },
                SERVICE_TABLE_ENTRYW::default(),
            ];
            if unsafe { StartServiceCtrlDispatcherW(table.as_ptr()) } == 0 {
                return Err(io::Error::last_os_error().into());
            }
            Ok(())
        }
        _ => Err("invalid invocation".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fixed_lowercase_hex_can_cross_the_service_boundary() {
        assert!(token(&"ab".repeat(32), 64));
        for bad in ["aa", &"A".repeat(64), &"0".repeat(65), &"/".repeat(64)] {
            assert!(!token(bad, 64));
        }
    }

    #[test]
    fn apply_rechecks_the_feed_even_for_a_matching_cached_file() {
        let root = tempfile::tempdir().unwrap();
        let installed = Installed {
            version: super::super::Version::parse("1.0.0").unwrap(),
            updates: PathBuf::new(),
            app: root.path().join("Muster.exe"),
            pid: 1,
        };
        let cache = installed.cache();
        fs::create_dir(&cache).unwrap();
        let sha = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(b"msi"));
        let feed = serde_json::to_vec(&serde_json::json!({
            "version":"1.0.1","file":"Muster-1.0.1-x64.msi","size":3,"sha256":sha,
            "upgrade_code":super::super::UPGRADE_CODE
        }))
        .unwrap();
        assert!(package(&feed, &installed, &sha).is_ok());
        assert!(package(&feed, &installed, &"0".repeat(64)).is_err());
        fs::write(cache.join("release.msi"), b"msi").unwrap();
        fs::write(cache.join("feed.json"), feed).unwrap();
        fs::write(cache.join("feed.sig"), b"invalid").unwrap();
        assert!(verify(&installed, &sha, &accepted()).is_err());
    }

    #[test]
    fn a_requested_digest_selects_only_among_the_accepted_channels() {
        use p256::{
            ecdsa::{Signature, SigningKey, signature::Signer},
            pkcs8::EncodePublicKey,
        };
        let root = tempfile::tempdir().unwrap();
        let installed = Installed {
            version: super::super::Version::parse("1.0.0").unwrap(),
            updates: PathBuf::new(),
            app: root.path().join("Muster.exe"),
            pid: 1,
        };
        let cache = installed.cache();
        fs::create_dir(&cache).unwrap();
        let digest = |data: &[u8]| hex::encode(<sha2::Sha256 as sha2::Digest>::digest(data));
        let feed = |version: &str, data: &[u8]| {
            serde_json::to_vec(&serde_json::json!({
                "version": version, "file": format!("Muster-{version}-x64.msi"),
                "size": data.len(), "sha256": digest(data),
                "upgrade_code": super::super::UPGRADE_CODE
            }))
            .unwrap()
        };
        let key = SigningKey::from_slice(&[9; 32]).unwrap();
        let public = key.verifying_key().to_public_key_pem(Default::default());
        let public = public.unwrap();
        let release = Channel {
            feed: super::super::FEED,
            key: "",
        };
        let test = Channel {
            feed: super::super::TEST_FEED,
            key: &public,
        };
        let fetch = |channel: &Channel| match channel.feed {
            super::super::FEED => Ok((feed("1.0.1", b"release"), b"r".to_vec())),
            _ => Ok((feed("1.0.2", b"test"), b"t".to_vec())),
        };
        let (wanted, both) = (digest(b"test"), [release, test]);
        let (package, _, signature) = offered(&installed, &wanted, &both, fetch).unwrap();
        assert_eq!(
            (package.file.as_str(), &signature[..]),
            ("Muster-1.0.2-x64.msi", &b"t"[..])
        );
        let (package, ..) = offered(&installed, &digest(b"release"), &both, fetch).unwrap();
        assert_eq!(package.file, "Muster-1.0.1-x64.msi");
        // Off, or a digest nobody published.
        assert!(offered(&installed, &wanted, &[release], fetch).is_err());
        assert!(offered(&installed, &digest(b"other"), &both, fetch).is_err());
        assert!(offered(&installed, &wanted, &[], fetch).is_err());
        // The release feed cannot be read: a test version still can.
        let fetch = |channel: &Channel| match channel.feed {
            super::super::FEED => Err("404".to_string()),
            _ => fetch(channel),
        };
        assert!(offered(&installed, &wanted, &both, fetch).is_ok());

        // Staged while test versions were allowed, refused once they are not.
        let bytes = feed("1.0.2", b"test");
        let name = super::super::TEST_FEED.as_bytes();
        let signature: Signature = key.sign(&[name, b"\n", &bytes[..]].concat());
        fs::write(cache.join("release.msi"), b"test").unwrap();
        fs::write(cache.join("feed.json"), &bytes).unwrap();
        fs::write(cache.join("feed.sig"), signature.to_der().as_bytes()).unwrap();
        assert!(verify(&installed, &wanted, &both).is_ok());
        assert!(verify(&installed, &wanted, &[release]).is_err());
    }
}
