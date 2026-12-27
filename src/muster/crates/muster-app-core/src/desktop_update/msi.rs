//! Full Windows Installer upgrades (ADR 0021). Both the client and the
//! system service verify the signed feed independently. Only the service
//! writes to the protected cache or invokes Windows Installer.
#[cfg(windows)]
pub mod service;
#[cfg(windows)]
pub mod test_updates;
use muster_i18n::t;
use serde::Deserialize;
use std::{
    fmt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// The signed feed, beside `releases.<channel>.json` under the desktop base.
pub const FEED: &str = "msi.win-x64.json";
/// The feed of test versions, in the same directory.
pub const TEST_FEED: &str = "msi.win-x64.test.json";
pub const UPGRADE_CODE: &str = "{4A7EEB7D-76C7-4F19-9E56-0304154596A2}";
/// The component of `Muster.exe`: uuid5(upgrade code, "muster.exe"), as
/// build-msi.py derives every payload component. Its key path tells whether
/// this process is the MSI's copy of the app.
pub const APP_COMPONENT: &str = "{E23BF7A7-ECFF-5FEE-BF7C-DC4F753F73F2}";
/// Where the MSI records the current product and the enrolled
/// account (HKLM, 64-bit view).
pub const STATE_KEY: &str = r"SOFTWARE\Muster\Installer";
const MAX_PACKAGE: u64 = 1024 * 1024 * 1024;
const MAX_FEED: usize = 64 * 1024;
/// Windows Installer exit codes for an applied package: success, and success
/// pending a reboot.
const APPLIED: [i32; 3] = [0, 1641, 3010];
/// Another installation was in progress (ERROR_INSTALL_ALREADY_RUNNING).
const INSTALLER_BUSY: i32 = 1618;
/// How long unattended checks leave a package alone after Windows Installer was
/// busy, so a stuck installation does not close Muster every hour.
const BUSY_BACKOFF: Duration = Duration::from_secs(4 * 60 * 60);

/// A Windows Installer product version: major.minor.build within its limits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u8, u8, u16);

impl Version {
    pub fn parse(value: &str) -> Option<Self> {
        let mut parts = value.split('.');
        let mut part = || -> Option<u32> {
            let text = parts.next()?;
            // Decimal only, no sign, no leading zeros: one spelling each.
            if text.is_empty()
                || text.len() > 5
                || !text.bytes().all(|b| b.is_ascii_digit())
                || (text.len() > 1 && text.starts_with('0'))
            {
                return None;
            }
            text.parse().ok()
        };
        let (major, minor, build) = (part()?, part()?, part()?);
        if parts.next().is_some() {
            return None;
        }
        Some(Self(
            u8::try_from(major).ok()?,
            u8::try_from(minor).ok()?,
            u16::try_from(build).ok()?,
        ))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// What Windows Installer reports about this machine's MSI installation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Installed {
    pub version: Version,
    /// The cache for downloaded packages and their results.
    pub updates: PathBuf,
    /// This process's executable, relaunched after the package.
    pub app: PathBuf,
    pub pid: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Feed {
    upgrade_code: String,
    version: String,
    file: String,
    size: u64,
    sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub version: Version,
    pub file: String,
    pub size: u64,
    pub sha256: String,
}

pub fn select(bytes: &[u8], current: Version) -> Result<Option<Package>, String> {
    let invalid = || t!(desktop_update::INVALID_PACKAGE);
    let feed: Feed = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if feed.upgrade_code != UPGRADE_CODE {
        return Err(t!(desktop_update::MSI_WRONG_PRODUCT));
    }
    let version = Version::parse(&feed.version).ok_or_else(invalid)?;
    if feed.file != format!("Muster-{version}-x64.msi")
        || !(1..=MAX_PACKAGE).contains(&feed.size)
        || feed.sha256.len() != 64
        || !feed.sha256.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return Err(invalid());
    }
    Ok((version > current).then(|| Package {
        version,
        file: feed.file,
        size: feed.size,
        sha256: feed.sha256.to_ascii_lowercase(),
    }))
}

/// A feed and the key that signs it. The signature covers the feed's file
/// name, so neither key can speak for the other channel.
#[derive(Clone, Copy)]
struct Channel<'a> {
    feed: &'a str,
    key: &'a str,
}

const RELEASE: Channel = Channel {
    feed: FEED,
    key: super::PUBLIC_KEY,
};
const TEST: Channel = Channel {
    feed: TEST_FEED,
    key: super::TEST_PUBLIC_KEY,
};

impl Channel<'_> {
    #[cfg(any(windows, test))]
    fn is_available(&self) -> bool {
        !self.key.trim().is_empty()
    }

    fn verify(&self, bytes: &[u8], signature: &[u8]) -> Result<(), String> {
        super::verify_signature(self.feed, bytes, signature, self.key)
    }

    /// The published feed and its signature, once that signature is right.
    fn fetch(&self) -> Result<(Vec<u8>, Vec<u8>), String> {
        let rt = super::runtime().map_err(|e| e.to_string())?;
        let (bytes, signature) = rt
            .block_on(async {
                let bytes = super::fetch(self.feed, MAX_FEED).await?;
                let signature = super::fetch(&format!("{}.sig", self.feed), 256).await?;
                Ok::<_, velopack::Error>((bytes, signature))
            })
            .map_err(|e| e.to_string())?;
        self.verify(&bytes, &signature)?;
        Ok((bytes, signature))
    }
}

/// The channels this PC accepts at this moment, releases first. The app and
/// the service each ask when they act, never each other.
fn accepted() -> Vec<Channel<'static>> {
    let mut channels = vec![RELEASE];
    if os::test_updates_on() {
        channels.push(TEST);
    }
    channels
}

/// The feed the service staged a package with, if one of `channels` signed it.
fn cached_feed(cache: &Path, channels: &[Channel]) -> Result<Vec<u8>, String> {
    let read = |name: &str| std::fs::read(cache.join(name)).map_err(|e| e.to_string());
    let (bytes, signature) = (read("feed.json")?, read("feed.sig")?);
    let mut result = Err(t!(desktop_update::INVALID_SIGNATURE));
    for channel in channels {
        result = channel.verify(&bytes, &signature);
        if result.is_ok() {
            break;
        }
    }
    result.map(|()| bytes)
}

/// The waiter records here the Windows Installer code of an attempt that did
/// not apply the package, and removes it when one does.
fn failure_marker(updates: &Path, package: &Package) -> PathBuf {
    updates.join(format!("{}.failed", package.file))
}

/// What an earlier attempt at this package means for an unattended check. A
/// refusal stays for this version: the app does not close every hour to fail
/// the same way. A busy Windows Installer holds the package back for
/// [`BUSY_BACKOFF`]. A newer release, or a check the person asked for, tries
/// again.
fn earlier_failure(updates: &Path, package: &Package, now: SystemTime) -> Option<String> {
    let marker = failure_marker(updates, package);
    let code = std::fs::read_to_string(&marker).ok()?;
    let code = code.trim();
    if code == INSTALLER_BUSY.to_string() {
        let written = std::fs::metadata(&marker).and_then(|m| m.modified()).ok()?;
        // A marker from the future (the clock went back) does not hold.
        let recent = now
            .duration_since(written)
            .is_ok_and(|age| age < BUSY_BACKOFF);
        return recent.then(|| t!(desktop_update::MSI_INSTALLER_BUSY));
    }
    let log = r"UpdateCache\install.log";
    Some(t!(desktop_update::MSI_APPLY_FAILED, code = code, log = log))
}

pub struct Candidate {
    installed: Installed,
    /// Newest first, never empty.
    packages: Vec<Package>,
}

pub struct Prepared {
    installed: Installed,
    package: Package,
}

impl Candidate {
    pub fn version(&self) -> String {
        self.packages[0].version.to_string()
    }

    pub fn download(self) -> Result<Prepared, String> {
        let Self {
            installed,
            packages,
        } = self;
        std::fs::create_dir_all(&installed.updates).map_err(|e| e.to_string())?;
        let stage = |package: &Package| {
            os::stage(&package.sha256)?;
            verify_staged(&installed, package, &accepted())
        };
        let package = first_staged(packages, stage)?;
        Ok(Prepared { installed, package })
    }
}

/// The newest package that the service can get. One that the site does not
/// serve as signed leaves the next one to install.
fn first_staged(
    packages: Vec<Package>,
    stage: impl Fn(&Package) -> Result<(), String>,
) -> Result<Package, String> {
    let mut problem = None;
    for package in packages {
        match stage(&package) {
            Ok(()) => return Ok(package),
            Err(error) => {
                log::warn!("staging {} failed: {error}", package.file);
                problem = problem.or(Some(error));
            }
        }
    }
    Err(problem.unwrap_or_else(|| t!(desktop_update::INVALID_PACKAGE)))
}

/// Whether the cache holds this package from a channel that counts now. The
/// service decides that again; asking first keeps Muster running when it would
/// refuse.
fn verify_staged(
    installed: &Installed,
    package: &Package,
    channels: &[Channel],
) -> Result<(), String> {
    let cache = installed.cache();
    let bytes = cached_feed(&cache, channels)?;
    if select(&bytes, installed.version)?.as_ref() != Some(package) {
        return Err(t!(desktop_update::INVALID_PACKAGE));
    }
    super::verify_digest(&cache.join("release.msi"), package.size, &package.sha256)
        .map_err(|e| e.to_string())
}

impl Installed {
    fn cache(&self) -> PathBuf {
        self.app
            .parent()
            .expect("absolute MSI component")
            .join("UpdateCache")
    }
}

impl Prepared {
    pub fn version(&self) -> String {
        self.package.version.to_string()
    }

    pub fn apply(&self) -> Result<(), String> {
        verify_staged(&self.installed, &self.package, &accepted())?;
        os::spawn_waiter(&waiter_script(&self.installed, &self.package))
    }
}

pub fn check(installed: Installed, attended: bool) -> Result<Option<Candidate>, String> {
    let found = accepted()
        .iter()
        .map(|channel| {
            let (bytes, _) = channel.fetch()?;
            select(&bytes, installed.version)
        })
        .collect();
    let failed = |package: &Package| {
        (!attended)
            .then(|| earlier_failure(&installed.updates, package, SystemTime::now()))
            .flatten()
    };
    let packages = offers(found, failed)?;
    Ok((!packages.is_empty()).then_some(Candidate {
        installed,
        packages,
    }))
}

/// What the channels offer and did not fail here before, newest first; of the
/// same version, the one from the earlier channel. A channel that cannot be
/// read, or whose package failed, never hides what another one offers: it is
/// reported only when there is nothing else to install.
fn offers(
    found: Vec<Result<Option<Package>, String>>,
    failed: impl Fn(&Package) -> Option<String>,
) -> Result<Vec<Package>, String> {
    let mut packages: Vec<Package> = Vec::new();
    let mut problem = None;
    for result in found {
        let checked = result.and_then(|package| match package.as_ref().and_then(&failed) {
            Some(error) => Err(error),
            None => Ok(package),
        });
        match checked {
            Ok(Some(package)) if packages.iter().all(|p| p.version != package.version) => {
                packages.push(package);
            }
            Ok(_) => {}
            Err(error) => problem = problem.or(Some(error)),
        }
    }
    packages.sort_by_key(|package| std::cmp::Reverse(package.version));
    match problem {
        Some(error) if packages.is_empty() => Err(error),
        _ => Ok(packages),
    }
}

/// This process's MSI installation, if it is one: the product is installed
/// for the machine and this executable is its `Muster.exe`.
pub fn installed() -> Result<Option<Installed>, String> {
    os::installed()
}

/// Older waiters reopen the normal app without an argument. Only the
/// installed user-session app can claim a just-completed managed update.
/// No network access or permission to install is involved at startup.
pub fn take_restart() -> bool {
    if std::env::var_os("MUSTER_DIR").is_some() {
        return false;
    }
    installed()
        .ok()
        .flatten()
        .is_some_and(|app| claim_restart(&app, SystemTime::now(), &accepted()).is_some())
}

fn claim_restart(app: &Installed, now: SystemTime, channels: &[Channel]) -> Option<()> {
    use std::fs;
    let cache = app.cache();
    let result = cache.join("result");
    let written = fs::metadata(&result).ok()?.modified().ok()?;
    if now.duration_since(written).ok()? > Duration::from_secs(90) {
        return None;
    }
    let receipt = fs::read_to_string(result).ok()?;
    let (id, code) = receipt.split_once(' ')?;
    if id.len() != 32
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
        || !APPLIED.contains(&code.parse().ok()?)
    {
        return None;
    }
    let bytes = cached_feed(&cache, channels).ok()?;
    let package = select(&bytes, Version(0, 0, 0)).ok()??;
    if package.version != app.version {
        return None;
    }
    // Exclusive creation also covers simultaneous launches. Keep one small
    // marker per installed version, never a path supplied by the service caller.
    fs::create_dir_all(&app.updates).ok()?;
    fs::File::create_new(app.updates.join(format!("{}.resumed", app.version))).ok()?;
    Some(())
}

/// A PowerShell single-quoted literal.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "''"))
}

/// This waiter never elevates or selects an installer. Only it reopens the
/// GUI in the original user's session. Ignore receipts from earlier attempts.
fn waiter_script(installed: &Installed, package: &Package) -> String {
    let applied = APPLIED.map(|c| c.to_string()).join(",");
    format!(
        r#"$ErrorActionPreference = 'Stop'
$app = {app}
$result = {result}
$failed = {failed}
$gui = Get-Process -Id {pid} -ErrorAction SilentlyContinue
if ($gui -and $gui.Path -eq $app) {{ $gui.WaitForExit() }}
$code = 1603
try {{
    $id = [guid]::NewGuid().ToString('N')
    $sc = Join-Path ([Environment]::SystemDirectory) 'sc.exe'
    & $sc start MusterUpdate apply {digest} $id
    if ($LASTEXITCODE) {{ $code = $LASTEXITCODE }}
    else {{
        $timer = [Diagnostics.Stopwatch]::StartNew()
        while ($timer.Elapsed.TotalMinutes -lt 30) {{
            $receipt = Get-Content -LiteralPath $result -ErrorAction SilentlyContinue
            if ($receipt -match ('^' + $id + ' ([0-9]+)$')) {{ $code = [int]$Matches[1]; break }}
            if ($timer.Elapsed.TotalSeconds -gt 90 -and $receipt -ne "$id pending") {{ break }}
            Start-Sleep -Milliseconds 500
        }}
    }}
}} finally {{
    try {{
        if (@({applied}) -contains $code) {{ Remove-Item -LiteralPath $failed -ErrorAction SilentlyContinue }}
        else {{ Set-Content -LiteralPath $failed -Value $code -Encoding ascii }}
    }} finally {{ Start-Process -FilePath $app }}
}}
exit $code
"#,
        app = quoted(&installed.app),
        result = quoted(&installed.cache().join("result")),
        failed = quoted(&failure_marker(&installed.updates, package)),
        pid = installed.pid,
        digest = package.sha256,
    )
}

/// `-EncodedCommand` takes base64 of UTF-16LE: no script file and no
/// quoting through the command line.
fn encoded_command(script: &str) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(TABLE[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The OS calls: Windows Installer and registry queries, and starting the
/// waiter. Nothing else in the channel touches the platform.
#[cfg(windows)]
mod os {
    use super::*;
    use std::os::windows::{ffi::OsStringExt, process::CommandExt};
    use windows_sys::Win32::System::{
        ApplicationInstallationAndServicing::{
            INSTALLSTATE_DEFAULT, INSTALLSTATE_LOCAL, MsiGetComponentPathW, MsiGetProductInfoW,
            MsiQueryProductStateW,
        },
        Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW},
    };

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    fn string(buffer: &[u16]) -> PathBuf {
        let len = buffer.iter().position(|u| *u == 0).unwrap_or(buffer.len());
        PathBuf::from(std::ffi::OsString::from_wide(&buffer[..len]))
    }

    /// A text the MSI recorded about this installation, with its NUL.
    fn recorded(name: &str) -> Option<Vec<u16>> {
        // The longest is the text form of a SID (SECURITY_MAX_SID_STRING_CHARACTERS).
        let mut buffer = [0u16; 192];
        let mut size = std::mem::size_of_val(&buffer) as u32;
        let key = wide(STATE_KEY);
        let value = wide(name);
        let status = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key.as_ptr(),
                value.as_ptr(),
                RRF_RT_REG_SZ | RRF_SUBKEY_WOW6464KEY,
                std::ptr::null_mut(),
                buffer.as_mut_ptr().cast(),
                &mut size,
            )
        };
        (status == 0).then(|| buffer.to_vec())
    }

    pub(super) fn registration() -> Result<Option<Installed>, String> {
        let Some(product) = recorded("ProductCode") else {
            return Ok(None);
        };
        if unsafe { MsiQueryProductStateW(product.as_ptr()) } != INSTALLSTATE_DEFAULT {
            return Ok(None);
        }
        let component = wide(APP_COMPONENT);
        let mut path = [0u16; 1024];
        let mut len = path.len() as u32;
        let state = unsafe {
            MsiGetComponentPathW(
                product.as_ptr(),
                component.as_ptr(),
                path.as_mut_ptr(),
                &mut len,
            )
        };
        if state != INSTALLSTATE_LOCAL {
            return Err(t!(desktop_update::MSI_UNREADABLE));
        }
        let app = string(&path);
        if !app.is_absolute() || app.file_name() != Some("Muster.exe".as_ref()) {
            return Err(t!(desktop_update::MSI_UNREADABLE));
        }
        let mut version = [0u16; 64];
        let mut len = version.len() as u32;
        let attribute = wide("VersionString");
        if unsafe {
            MsiGetProductInfoW(
                product.as_ptr(),
                attribute.as_ptr(),
                version.as_mut_ptr(),
                &mut len,
            )
        } != 0
        {
            return Err(t!(desktop_update::MSI_UNREADABLE));
        }
        let version = Version::parse(&string(&version).to_string_lossy())
            .ok_or_else(|| t!(desktop_update::MSI_UNREADABLE))?;
        Ok(Some(Installed {
            version,
            updates: PathBuf::new(),
            app,
            pid: std::process::id(),
        }))
    }

    /// The account the installation serves.
    pub(super) fn enrolled_account() -> Option<String> {
        let sid = recorded("NodeSid")?;
        Some(string(&sid).to_string_lossy().into_owned()).filter(|sid| !sid.is_empty())
    }

    pub(super) fn test_updates_on() -> bool {
        test_updates::on()
    }

    pub(super) fn stage(sha: &str) -> Result<(), String> {
        service::stage(sha).map_err(|e| t!(desktop_update::MSI_WAITER_FAILED, error = e))
    }

    pub(super) fn installed() -> Result<Option<Installed>, String> {
        let Some(mut installed) = registration()? else {
            return Ok(None);
        };
        let app = std::env::current_exe().map_err(|e| e.to_string())?;
        if !installed
            .app
            .to_string_lossy()
            .eq_ignore_ascii_case(&app.to_string_lossy())
        {
            return Ok(None);
        }
        let local =
            std::env::var_os("LOCALAPPDATA").ok_or_else(|| t!(desktop_update::MSI_UNREADABLE))?;
        installed.updates = PathBuf::from(local).join("Muster").join("updates");
        Ok(Some(installed))
    }

    pub(super) fn spawn_waiter(script: &str) -> Result<(), String> {
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        let system = std::env::var_os("SystemRoot").ok_or("SystemRoot is not set")?;
        let powershell =
            PathBuf::from(system).join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
        std::process::Command::new(powershell)
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-WindowStyle",
                "Hidden",
                "-EncodedCommand",
                &encoded_command(script),
            ])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
            .spawn()
            .map(drop)
            .map_err(|e| t!(desktop_update::MSI_WAITER_FAILED, error = e))
    }
}

/// Other desktops have no MSI installation to service.
#[cfg(not(windows))]
mod os {
    use super::*;

    pub(super) fn installed() -> Result<Option<Installed>, String> {
        Ok(None)
    }

    pub(super) fn test_updates_on() -> bool {
        false
    }

    pub(super) fn stage(_: &str) -> Result<(), String> {
        Err(t!(desktop_update::MSI_UNREADABLE))
    }

    pub(super) fn spawn_waiter(script: &str) -> Result<(), String> {
        let _ = encoded_command(script);
        Err(t!(desktop_update::MSI_WAITER_FAILED, error = "not Windows"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::{
        ecdsa::{Signature, SigningKey, VerifyingKey, signature::Signer},
        pkcs8::{DecodePublicKey, EncodePublicKey},
    };
    use std::fs;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    fn feed(version: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({
            "upgrade_code": UPGRADE_CODE, "version": version,
            "file": format!("Muster-{version}-x64.msi"),
            "size": 24, "sha256": "ab".repeat(32)
        }))
        .unwrap()
    }

    #[test]
    fn versions_keep_windows_installer_limits_and_one_spelling() {
        assert_eq!(v("1.6.3").to_string(), "1.6.3");
        assert!(v("1.10.0") > v("1.9.9"));
        assert!(v("255.255.65535") > v("1.0.0"));
        for bad in [
            "256.0.0",
            "1.256.0",
            "1.0.65536",
            "1.0",
            "1.0.0.0",
            "01.0.0",
            "+1.0.0",
            "",
            "1..0",
        ] {
            assert_eq!(Version::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn requires_a_newer_release_msi_for_this_product_family() {
        let current = v("1.6.3");
        assert!(select(&feed("1.6.4"), current).unwrap().is_some());
        assert!(select(&feed("1.6.3"), current).unwrap().is_none());
        assert!(select(&feed("1.6.2"), current).unwrap().is_none());
        for (key, value) in [
            ("upgrade_code", "foreign".into()),
            ("version", "1.7".into()),
            ("file", "../release.msi".into()),
            ("file", "Muster-1.6.4-Debug-x64.msi".into()),
            ("file", "Muster-1.6.3-x64.msi".into()),
            ("size", 0.into()),
            ("size", (MAX_PACKAGE + 1).into()),
            ("sha256", "zz".repeat(32).into()),
            ("extra", true.into()),
        ] {
            let mut changed: serde_json::Value = serde_json::from_slice(&feed("1.6.4")).unwrap();
            changed[key] = value;
            assert!(select(&serde_json::to_vec(&changed).unwrap(), current).is_err());
        }
    }

    #[test]
    fn a_refused_package_is_reported_until_a_newer_release() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let package = select(&feed("1.6.5"), v("1.6.0")).unwrap().unwrap();
        assert_eq!(earlier_failure(dir.path(), &package, now), None);
        std::fs::write(failure_marker(dir.path(), &package), "1730\r\n").unwrap();
        let error = earlier_failure(dir.path(), &package, now).unwrap();
        assert!(error.contains("1730"), "{error}");
        // However long ago.
        let later = now + Duration::from_secs(30 * 24 * 60 * 60);
        assert!(earlier_failure(dir.path(), &package, later).is_some());
        let newer = select(&feed("1.6.6"), v("1.6.0")).unwrap().unwrap();
        assert_eq!(earlier_failure(dir.path(), &newer, now), None);
    }

    #[test]
    fn a_busy_windows_installer_holds_the_package_back_for_a_while() {
        let dir = tempfile::tempdir().unwrap();
        let package = select(&feed("1.6.5"), v("1.6.0")).unwrap().unwrap();
        let marker = failure_marker(dir.path(), &package);
        std::fs::write(&marker, "1618\r\n").unwrap();
        let written = std::fs::metadata(&marker).unwrap().modified().unwrap();
        let busy = earlier_failure(dir.path(), &package, written + Duration::from_secs(60));
        assert_eq!(busy, Some(t!(desktop_update::MSI_INSTALLER_BUSY)));
        assert_eq!(
            earlier_failure(dir.path(), &package, written + BUSY_BACKOFF),
            None
        );
        // A clock set back does not hold the package longer.
        assert_eq!(
            earlier_failure(dir.path(), &package, written - Duration::from_secs(60)),
            None
        );
    }

    fn key(seed: u8) -> (SigningKey, String) {
        let key = SigningKey::from_slice(&[seed; 32]).unwrap();
        let public = key.verifying_key().to_public_key_pem(Default::default());
        (key, public.unwrap())
    }

    /// Leaves in `cache` what the service keeps of a feed.
    fn cache_feed(cache: &Path, name: &str, bytes: &[u8], key: &SigningKey) {
        let signature: Signature = key.sign(&[name.as_bytes(), b"\n", bytes].concat());
        fs::write(cache.join("feed.json"), bytes).unwrap();
        fs::write(cache.join("feed.sig"), signature.to_der().as_bytes()).unwrap();
    }

    #[test]
    fn a_test_feed_counts_only_while_test_versions_are_allowed() {
        let dir = tempfile::tempdir().unwrap();
        let ((release_key, release), (test_key, test)) = (key(7), key(8));
        let release = Channel {
            feed: FEED,
            key: &release,
        };
        let test = Channel {
            feed: TEST_FEED,
            key: &test,
        };
        let bytes = feed("1.6.5");
        for (name, key, off, on) in [
            (FEED, &release_key, true, true),
            (TEST_FEED, &test_key, false, true),
            // Neither key speaks for the other channel.
            (FEED, &test_key, false, false),
            (TEST_FEED, &release_key, false, false),
        ] {
            cache_feed(dir.path(), name, &bytes, key);
            assert_eq!(cached_feed(dir.path(), &[release]).is_ok(), off, "{name}");
            let both = cached_feed(dir.path(), &[release, test]);
            assert_eq!(both.is_ok(), on, "{name}");
        }
        assert!(cached_feed(dir.path(), &[]).is_err());
    }

    #[test]
    fn the_compiled_test_key_is_absent_or_its_own() {
        assert!(RELEASE.is_available());
        if TEST.is_available() {
            assert_ne!(TEST.key.trim(), RELEASE.key.trim());
            VerifyingKey::from_public_key_pem(TEST.key).unwrap();
        }
        // Whatever this PC allows, releases come first.
        assert_eq!(accepted()[0].feed, FEED);
    }

    #[test]
    fn a_broken_test_feed_never_hides_a_release_nor_the_other_way_round() {
        let package = |version, digest: &str| {
            let mut package = select(&feed(version), v("1.0.0")).unwrap().unwrap();
            package.sha256 = digest.repeat(32);
            Ok(Some(package))
        };
        let error = |text: &str| Err(text.to_string());
        let pick = |found| {
            let found = offers(found, |p| {
                (p.version == v("9.9.9")).then(|| "failed".into())
            });
            found.map(|p| {
                let name = |p: &Package| format!("{} {}", p.version, &p.sha256[..2]);
                p.iter().map(name).collect::<Vec<_>>().join(", ")
            })
        };
        let is = |text: &str| Ok::<_, String>(text.to_string());
        // Release first, test versions second.
        assert_eq!(pick(vec![Ok(None), Ok(None)]), is(""));
        assert_eq!(
            pick(vec![package("1.6.5", "aa"), package("1.6.6", "bb")]),
            is("1.6.6 bb, 1.6.5 aa")
        );
        assert_eq!(
            pick(vec![package("1.6.7", "aa"), package("1.6.6", "bb")]),
            is("1.6.7 aa, 1.6.6 bb")
        );
        assert_eq!(
            pick(vec![package("1.6.7", "aa"), package("1.6.7", "bb")]),
            is("1.6.7 aa")
        );
        assert_eq!(
            pick(vec![package("1.6.5", "aa"), error("404")]),
            is("1.6.5 aa")
        );
        assert_eq!(
            pick(vec![error("404"), package("1.6.5", "bb")]),
            is("1.6.5 bb")
        );
        // A test version that failed here leaves the release to install.
        assert_eq!(
            pick(vec![package("1.6.5", "aa"), package("9.9.9", "bb")]),
            is("1.6.5 aa")
        );
        // With nothing to install, the problem is reported.
        assert_eq!(pick(vec![Ok(None), error("404")]), Err("404".into()));
        assert_eq!(
            pick(vec![Ok(None), package("9.9.9", "bb")]),
            Err("failed".into())
        );
        assert_eq!(pick(vec![error("one"), error("two")]), Err("one".into()));
    }

    #[test]
    fn a_package_the_site_does_not_serve_leaves_the_next_one() {
        let packages = || {
            ["1.6.6", "1.6.5"].map(|version| select(&feed(version), v("1.0.0")).unwrap().unwrap())
        };
        let staged = |bad: &[&str]| {
            let stage = |p: &Package| match bad.contains(&p.version.to_string().as_str()) {
                true => Err(format!("no {}", p.version)),
                false => Ok(()),
            };
            first_staged(packages().to_vec(), stage).map(|p| p.version.to_string())
        };
        assert_eq!(staged(&[]), Ok("1.6.6".into()));
        assert_eq!(staged(&["1.6.6"]), Ok("1.6.5".into()));
        // The newest one's problem is the one to show.
        assert_eq!(staged(&["1.6.6", "1.6.5"]), Err("no 1.6.6".into()));
    }

    #[test]
    fn muster_keeps_running_when_the_service_would_refuse_the_staged_package() {
        let dir = tempfile::tempdir().unwrap();
        let installed = Installed {
            version: v("1.6.4"),
            updates: dir.path().join("updates"),
            app: dir.path().join("Muster.exe"),
            pid: 42,
        };
        let cache = installed.cache();
        fs::create_dir(&cache).unwrap();
        let (signer, public) = key(8);
        let test = Channel {
            feed: TEST_FEED,
            key: &public,
        };
        let package = |version: &str| {
            let bytes = serde_json::to_vec(&serde_json::json!({
                "upgrade_code": UPGRADE_CODE, "version": version,
                "file": format!("Muster-{version}-x64.msi"), "size": 3,
                "sha256": hex::encode(<sha2::Sha256 as sha2::Digest>::digest(b"msi"))
            }));
            let bytes = bytes.unwrap();
            (select(&bytes, installed.version).unwrap().unwrap(), bytes)
        };
        let (staged, bytes) = package("1.6.5");
        cache_feed(&cache, TEST_FEED, &bytes, &signer);
        fs::write(cache.join("release.msi"), b"msi").unwrap();
        assert_eq!(verify_staged(&installed, &staged, &[RELEASE, test]), Ok(()));
        // The permission went away, or something else was staged meanwhile.
        assert!(verify_staged(&installed, &staged, &[RELEASE]).is_err());
        assert!(verify_staged(&installed, &package("1.6.6").0, &[test]).is_err());
        fs::write(cache.join("release.msi"), b"xxx").unwrap();
        assert!(verify_staged(&installed, &staged, &[test]).is_err());
    }

    #[test]
    fn restart_requires_a_fresh_success_for_this_signed_version_and_is_consumed_once() {
        let dir = tempfile::tempdir().unwrap();
        let mut app = Installed {
            version: v("1.6.5"),
            updates: dir.path().join("updates"),
            app: dir.path().join("Muster.exe"),
            pid: 42,
        };
        let cache = app.cache();
        fs::create_dir(&cache).unwrap();
        let (key, public) = key(7);
        let channels = [Channel {
            feed: FEED,
            key: &public,
        }];
        let claim = |app: &Installed, now| claim_restart(app, now, &channels);
        let bytes = feed("1.6.5");
        cache_feed(&cache, FEED, &bytes, &key);
        let receipt = cache.join("result");
        for code in ["pending", "1603", "1618"] {
            fs::write(&receipt, format!("{} {code}", "a".repeat(32))).unwrap();
            assert!(claim(&app, SystemTime::now()).is_none());
        }
        fs::write(&receipt, format!("{} 0", "a".repeat(32))).unwrap();
        let now = fs::metadata(&receipt).unwrap().modified().unwrap();
        assert!(claim(&app, now + Duration::from_secs(91)).is_none());
        assert!(claim(&app, now - Duration::from_secs(1)).is_none());
        app.version = v("1.6.4");
        assert!(claim(&app, now).is_none());
        app.version = v("1.6.5");
        fs::write(cache.join("feed.json"), feed("1.6.6")).unwrap();
        assert!(claim(&app, now).is_none());
        fs::write(cache.join("feed.json"), bytes).unwrap();
        assert!(claim(&app, now).is_some());
        assert!(claim(&app, now).is_none());
    }

    #[test]
    fn the_waiter_only_requests_the_service_and_reopens_as_the_user() {
        let package = select(&feed("1.6.5"), v("1.6.0")).unwrap().unwrap();
        let script = waiter_script(
            &Installed {
                version: v("1.6.0"),
                pid: 4242,
                app: r"C:\Program Files\Muster\Muster.exe".into(),
                updates: r"C:\Users\o'neil\updates".into(),
            },
            &package,
        );
        assert!(script.contains("o''neil"));
        assert!(script.contains("$gui.Path -eq $app"));
        assert!(
            script.find("$gui.WaitForExit()").unwrap()
                < script.find("start MusterUpdate apply").unwrap()
        );
        assert!(script.contains("finally { Start-Process -FilePath $app }"));
        assert!(script.contains("@(0,1641,3010)"));
        assert!(!script.contains("msiexec") && !script.contains("RunAs"));
    }

    #[test]
    fn encodes_powershell_commands_as_utf16_base64() {
        assert_eq!(encoded_command(""), "");
        assert_eq!(encoded_command("a"), "YQA=");
        assert_eq!(encoded_command("ab"), "YQBiAA==");
        assert_eq!(encoded_command("dir"), "ZABpAHIA");
    }
}
