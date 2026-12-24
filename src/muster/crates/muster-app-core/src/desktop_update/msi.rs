//! Full Windows Installer upgrades (ADR 0021). Both the client and the
//! system service verify the signed feed independently. Only the service
//! writes to the protected cache or invokes Windows Installer.
#[cfg(windows)]
pub mod service;
use muster_i18n::t;
use serde::Deserialize;
use std::{
    fmt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// The signed feed, beside `releases.<channel>.json` under the desktop base.
pub const FEED: &str = "msi.win-x64.json";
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

fn signed_feed() -> Result<(Vec<u8>, Vec<u8>), String> {
    let rt = super::runtime().map_err(|e| e.to_string())?;
    let (bytes, signature) = rt
        .block_on(async {
            let bytes = super::fetch(FEED, MAX_FEED).await?;
            let signature = super::fetch(&format!("{FEED}.sig"), 256).await?;
            Ok::<_, velopack::Error>((bytes, signature))
        })
        .map_err(|e| e.to_string())?;
    super::verify_signature(FEED, &bytes, &signature, super::PUBLIC_KEY)?;
    Ok((bytes, signature))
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
    package: Package,
}

pub struct Prepared(Candidate);

impl Candidate {
    pub fn version(&self) -> String {
        self.package.version.to_string()
    }

    pub fn download(self) -> Result<Prepared, String> {
        std::fs::create_dir_all(&self.installed.updates).map_err(|e| e.to_string())?;
        os::stage(&self.package.sha256)?;
        let prepared = Prepared(self);
        prepared.verify()?;
        Ok(prepared)
    }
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
    fn verify(&self) -> Result<(), String> {
        let Candidate { installed, package } = &self.0;
        super::verify_digest(
            &installed.cache().join("release.msi"),
            package.size,
            &package.sha256,
        )
        .map_err(|e| e.to_string())
    }

    pub fn apply(&self) -> Result<(), String> {
        self.verify()?;
        let Candidate { installed, package } = &self.0;
        os::spawn_waiter(&waiter_script(installed, package))
    }
}

pub fn check(installed: Installed, attended: bool) -> Result<Option<Candidate>, String> {
    let (bytes, _) = signed_feed()?;
    let Some(package) = select(&bytes, installed.version)? else {
        return Ok(None);
    };
    if !attended {
        if let Some(error) = earlier_failure(&installed.updates, &package, SystemTime::now()) {
            return Err(error);
        }
    }
    Ok(Some(Candidate { installed, package }))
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
        .is_some_and(|app| claim_restart(&app, SystemTime::now(), super::PUBLIC_KEY).is_some())
}

fn claim_restart(app: &Installed, now: SystemTime, key: &str) -> Option<()> {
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
    let bytes = fs::read(cache.join("feed.json")).ok()?;
    let signature = fs::read(cache.join("feed.sig")).ok()?;
    super::verify_signature(FEED, &bytes, &signature, key).ok()?;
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

    fn product_code() -> Option<Vec<u16>> {
        let mut buffer = [0u16; 64];
        let mut size = std::mem::size_of_val(&buffer) as u32;
        let key = wide(STATE_KEY);
        let value = wide("ProductCode");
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
        let Some(product) = product_code() else {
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

    #[test]
    fn restart_requires_a_fresh_success_for_this_signed_version_and_is_consumed_once() {
        use p256::{
            ecdsa::{Signature, SigningKey, signature::Signer},
            pkcs8::EncodePublicKey,
        };
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let mut app = Installed {
            version: v("1.6.5"),
            updates: dir.path().join("updates"),
            app: dir.path().join("Muster.exe"),
            pid: 42,
        };
        let cache = app.cache();
        fs::create_dir(&cache).unwrap();
        let key = SigningKey::from_slice(&[7; 32]).unwrap();
        let public = key
            .verifying_key()
            .to_public_key_pem(Default::default())
            .unwrap();
        let bytes = feed("1.6.5");
        let signature: Signature = key.sign(&[b"msi.win-x64.json\n".as_slice(), &bytes].concat());
        fs::write(cache.join("feed.json"), &bytes).unwrap();
        fs::write(cache.join("feed.sig"), signature.to_der().as_bytes()).unwrap();
        let receipt = cache.join("result");
        for code in ["pending", "1603", "1618"] {
            fs::write(&receipt, format!("{} {code}", "a".repeat(32))).unwrap();
            assert!(claim_restart(&app, SystemTime::now(), &public).is_none());
        }
        fs::write(&receipt, format!("{} 0", "a".repeat(32))).unwrap();
        let now = fs::metadata(&receipt).unwrap().modified().unwrap();
        assert!(claim_restart(&app, now + Duration::from_secs(91), &public).is_none());
        assert!(claim_restart(&app, now - Duration::from_secs(1), &public).is_none());
        app.version = v("1.6.4");
        assert!(claim_restart(&app, now, &public).is_none());
        app.version = v("1.6.5");
        fs::write(cache.join("feed.json"), feed("1.6.6")).unwrap();
        assert!(claim_restart(&app, now, &public).is_none());
        fs::write(cache.join("feed.json"), bytes).unwrap();
        assert!(claim_restart(&app, now, &public).is_some());
        assert!(claim_restart(&app, now, &public).is_none());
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
