//! The Windows Installer servicing channel (ADR 0360, ADR 0418).
//!
//! An administrator installs the per-machine MSI once. It registers the
//! publisher's signing certificate in MsiPatchCertificate, so Windows
//! Installer elevates a patch signed with that certificate for a standard
//! user without a UAC prompt. This module finds the patch for the installed
//! baseline in a feed signed with the desktop feed key, downloads it, checks
//! its size and SHA-256, and has Windows Installer apply it after the app has
//! exited. Windows Installer, not this module, decides whether the patch's
//! signer may elevate.
//!
//! Everything here except [`os`] is platform-neutral, so the feed, selection
//! and waiter rules run in the tests of every desktop build.
use muster_i18n::t;
use serde::Deserialize;
use std::{
    fmt,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

/// The signed feed, beside `releases.<channel>.json` under the desktop base.
pub const FEED: &str = "msi.win-x64.json";
/// The servicing line's product code; build-msi.py authors the same value.
pub const PRODUCT_CODE: &str = "{85A4C336-C706-4CBC-A475-2E29F27B938B}";
/// The component of `Muster.exe`: uuid5(upgrade code, "muster.exe"), as
/// build-msi.py derives every payload component. Its key path tells whether
/// this process is the MSI's copy of the app.
pub const APP_COMPONENT: &str = "{E23BF7A7-ECFF-5FEE-BF7C-DC4F753F73F2}";
/// Where the MSI records the baseline its patches target and the enrolled
/// account (HKLM, 64-bit view).
pub const STATE_KEY: &str = r"SOFTWARE\Muster\Installer";
const MAX_PATCH: u64 = 1024 * 1024 * 1024;
const MAX_FEED: usize = 64 * 1024;
/// Windows Installer exit codes for an applied patch: success, and success
/// pending a reboot.
const APPLIED: [i32; 3] = [0, 1641, 3010];
/// Another installation was in progress (ERROR_INSTALL_ALREADY_RUNNING).
const INSTALLER_BUSY: i32 = 1618;
/// How long unattended checks leave a patch alone after Windows Installer was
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
    /// The product version with every applied patch.
    pub version: Version,
    /// The version of the MSI the administrator installed; every patch in a
    /// servicing line targets it.
    pub baseline: Version,
    /// The cache for downloaded patches and their results.
    pub updates: PathBuf,
    /// This process's executable, relaunched after the patch.
    pub app: PathBuf,
    pub pid: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Feed {
    product_code: String,
    version: String,
    patches: Vec<FeedPatch>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FeedPatch {
    baseline: String,
    file: String,
    size: u64,
    sha256: String,
}

/// One verified feed entry: the cumulative patch from the installed
/// baseline to the published version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Patch {
    pub version: Version,
    pub file: String,
    pub size: u64,
    pub sha256: String,
}

/// The file name build-msi.py gives a patch; a feed entry must use it.
pub fn patch_file_name(version: Version, baseline: Version) -> String {
    format!("Muster-{version}-from-{baseline}-x64.msp")
}

/// Choose the patch this installation should apply from verified feed
/// bytes. `None`: the installation is current (or newer than the feed).
pub fn select(bytes: &[u8], installed: &Installed) -> Result<Option<Patch>, String> {
    let invalid = || t!(desktop_update::INVALID_PACKAGE);
    let feed: Feed = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if !feed.product_code.eq_ignore_ascii_case(PRODUCT_CODE) {
        return Err(t!(desktop_update::MSI_WRONG_PRODUCT));
    }
    let version = Version::parse(&feed.version).ok_or_else(invalid)?;
    let mut chosen = None;
    for entry in feed.patches {
        let baseline = Version::parse(&entry.baseline).ok_or_else(invalid)?;
        if baseline >= version
            || entry.file != patch_file_name(version, baseline)
            || entry.size == 0
            || entry.size > MAX_PATCH
            || entry.sha256.len() != 64
            || !entry.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(invalid());
        }
        if baseline == installed.baseline {
            if chosen.is_some() {
                return Err(invalid());
            }
            chosen = Some(Patch {
                version,
                file: entry.file,
                size: entry.size,
                sha256: entry.sha256.to_ascii_lowercase(),
            });
        }
    }
    if version <= installed.version {
        return Ok(None);
    }
    match chosen {
        Some(patch) => Ok(Some(patch)),
        // A newer release that cannot reach this baseline: the
        // administrator installs a newer MSI once (ADR 0418).
        None => Err(t!(
            desktop_update::MSI_NO_PATCH_FOR_BASELINE,
            version = version,
            baseline = installed.baseline
        )),
    }
}

/// The waiter records here the Windows Installer code of an attempt that did
/// not apply the patch, and removes it when one does.
fn failure_marker(updates: &Path, patch: &Patch) -> PathBuf {
    updates.join(format!("{}.failed", patch.file))
}

/// What an earlier attempt at this patch means for an unattended check. A
/// refusal stays for this version: the app does not close every hour to fail
/// the same way. A busy Windows Installer holds the patch back for
/// [`BUSY_BACKOFF`]. A newer release, or a check the person asked for, tries
/// again.
fn earlier_failure(updates: &Path, patch: &Patch, now: SystemTime) -> Option<String> {
    let marker = failure_marker(updates, patch);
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
    let log = updates.join(format!("{}.log", patch.file));
    Some(t!(
        desktop_update::MSI_APPLY_FAILED,
        code = code,
        log = log.display()
    ))
}

pub struct Candidate {
    installed: Installed,
    patch: Patch,
}

pub struct Prepared {
    installed: Installed,
    patch: Patch,
    path: PathBuf,
}

impl Candidate {
    pub fn version(&self) -> String {
        self.patch.version.to_string()
    }

    pub fn download(self) -> Result<Prepared, String> {
        std::fs::create_dir_all(&self.installed.updates).map_err(|e| e.to_string())?;
        let path = self.installed.updates.join(&self.patch.file);
        // A verified copy from an earlier attempt is reused; anything else
        // is replaced. Only a fully verified file takes the final name.
        if super::verify_digest(&path, self.patch.size, &self.patch.sha256).is_err() {
            let partial = path.with_extension("msp.partial");
            super::runtime()
                .map_err(|e| e.to_string())?
                .block_on(super::download_to(
                    &self.patch.file,
                    &partial,
                    self.patch.size,
                ))
                .map_err(|e| e.to_string())?;
            super::verify_digest(&partial, self.patch.size, &self.patch.sha256)
                .map_err(|e| e.to_string())?;
            std::fs::rename(&partial, &path).map_err(|e| e.to_string())?;
        }
        Ok(Prepared {
            installed: self.installed,
            patch: self.patch,
            path,
        })
    }
}

impl Prepared {
    /// Starts the waiter that applies the patch once this process has
    /// exited. The shell then exits on `FinishDesktopUpdate`.
    pub fn apply(&self) -> Result<(), String> {
        super::verify_digest(&self.path, self.patch.size, &self.patch.sha256)
            .map_err(|e| e.to_string())?;
        let script = waiter_script(&Waiter {
            pid: self.installed.pid,
            app: &self.installed.app,
            patch: &self.path,
            log: &self
                .installed
                .updates
                .join(format!("{}.log", self.patch.file)),
            failed: &failure_marker(&self.installed.updates, &self.patch),
        });
        os::spawn_waiter(&script)
    }
}

/// The servicing check on an MSI installation: fetch and verify the signed
/// feed, then select the patch for this baseline. `attended`: the person
/// asked, so an earlier failure of the same patch does not hold it back.
pub fn check(installed: Installed, attended: bool) -> Result<Option<Candidate>, String> {
    let rt = super::runtime().map_err(|e| e.to_string())?;
    let (bytes, signature) = rt
        .block_on(async {
            let bytes = super::fetch(FEED, MAX_FEED).await?;
            let signature = super::fetch(&format!("{FEED}.sig"), 256).await?;
            Ok::<_, velopack::Error>((bytes, signature))
        })
        .map_err(|e| e.to_string())?;
    super::verify_signature(FEED, &bytes, &signature, super::PUBLIC_KEY)?;
    let Some(patch) = select(&bytes, &installed)? else {
        return Ok(None);
    };
    if !attended {
        if let Some(error) = earlier_failure(&installed.updates, &patch, SystemTime::now()) {
            return Err(error);
        }
    }
    Ok(Some(Candidate { installed, patch }))
}

/// This process's MSI installation, if it is one: the product is installed
/// for the machine and this executable is its `Muster.exe`.
pub fn installed() -> Result<Option<Installed>, String> {
    os::installed()
}

struct Waiter<'a> {
    pid: u32,
    app: &'a Path,
    patch: &'a Path,
    log: &'a Path,
    failed: &'a Path,
}

/// A PowerShell single-quoted literal.
fn quoted(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "''"))
}

/// The detached waiter. It never patches under a running app: it waits for
/// this process (matched by id and executable, so a reused id is not
/// mistaken for it) for as long as it runs, since the daemon is already
/// stopped. Then it runs Windows Installer quietly without a reboot, records
/// an attempt that did not apply the patch for the next check, and opens the
/// app again whatever happened, even if a step threw.
fn waiter_script(w: &Waiter<'_>) -> String {
    let applied = APPLIED.map(|c| c.to_string()).join(",");
    format!(
        "$ErrorActionPreference = 'Stop'\n\
         $app = {app}\n\
         $patch = {patch}\n\
         $log = {log}\n\
         $failed = {failed}\n\
         $gui = Get-Process -Id {pid} -ErrorAction SilentlyContinue\n\
         if ($gui -and $gui.Path -eq $app) {{ $gui.WaitForExit() }}\n\
         try {{\n\
         $msiexec = Join-Path ([Environment]::SystemDirectory) 'msiexec.exe'\n\
         $arguments = '/p \"' + $patch + '\" /qn /norestart /l*v \"' + $log + '\"'\n\
         $code = (Start-Process -FilePath $msiexec -ArgumentList $arguments -Wait -PassThru).ExitCode\n\
         if (@({applied}) -contains $code) {{ Remove-Item -LiteralPath $patch, $failed -ErrorAction SilentlyContinue }}\n\
         else {{ Set-Content -LiteralPath $failed -Value $code -Encoding ascii }}\n\
         }} finally {{\n\
         Start-Process -FilePath $app\n\
         }}\n\
         exit $code\n",
        app = quoted(w.app),
        patch = quoted(w.patch),
        log = quoted(w.log),
        failed = quoted(w.failed),
        pid = w.pid,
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

    fn baseline() -> Option<Version> {
        let mut buffer = [0u16; 64];
        let mut size = std::mem::size_of_val(&buffer) as u32;
        let key = wide(STATE_KEY);
        let value = wide("Baseline");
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
        (status == 0).then(|| Version::parse(&string(&buffer).to_string_lossy()))?
    }

    pub(super) fn installed() -> Result<Option<Installed>, String> {
        let product = wide(PRODUCT_CODE);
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
        let app = std::env::current_exe().map_err(|e| e.to_string())?;
        // A portable copy running beside an MSI installation keeps its own
        // update path; only the MSI's Muster.exe is serviced here.
        let same = |a: &Path, b: &Path| {
            a.as_os_str()
                .to_string_lossy()
                .eq_ignore_ascii_case(&b.as_os_str().to_string_lossy())
        };
        if state != INSTALLSTATE_LOCAL || !same(&string(&path), &app) {
            return Ok(None);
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
        let (Some(version), Some(baseline)) = (
            Version::parse(&string(&version).to_string_lossy()),
            baseline(),
        ) else {
            return Err(t!(desktop_update::MSI_UNREADABLE));
        };
        let local =
            std::env::var_os("LOCALAPPDATA").ok_or_else(|| t!(desktop_update::MSI_UNREADABLE))?;
        Ok(Some(Installed {
            version,
            baseline,
            updates: PathBuf::from(local).join("Muster").join("updates"),
            app,
            pid: std::process::id(),
        }))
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

    fn installed(version: &str, baseline: &str) -> Installed {
        Installed {
            version: v(version),
            baseline: v(baseline),
            updates: PathBuf::from("updates"),
            app: PathBuf::from("Muster.exe"),
            pid: 42,
        }
    }

    fn feed(version: &str, baselines: &[&str]) -> Vec<u8> {
        let patches: Vec<_> = baselines
            .iter()
            .map(|b| {
                serde_json::json!({
                    "baseline": b,
                    "file": patch_file_name(v(version), v(b)),
                    "size": 1234,
                    "sha256": "AB".repeat(32),
                })
            })
            .collect();
        serde_json::to_vec(&serde_json::json!({
            "product_code": PRODUCT_CODE,
            "version": version,
            "patches": patches,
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
    fn selects_the_patch_for_the_installed_baseline() {
        let bytes = feed("1.6.5", &["1.6.0", "1.6.2"]);
        let patch = select(&bytes, &installed("1.6.3", "1.6.2"))
            .unwrap()
            .unwrap();
        assert_eq!(patch.version, v("1.6.5"));
        assert_eq!(patch.file, "Muster-1.6.5-from-1.6.2-x64.msp");
        assert_eq!(patch.sha256, "ab".repeat(32));
        // A patched installation still takes the cumulative patch from its
        // baseline.
        let from_first = select(&bytes, &installed("1.6.4", "1.6.0"))
            .unwrap()
            .unwrap();
        assert_eq!(from_first.file, "Muster-1.6.5-from-1.6.0-x64.msp");
    }

    #[test]
    fn a_current_or_newer_installation_needs_no_patch() {
        let bytes = feed("1.6.5", &["1.6.0"]);
        assert_eq!(select(&bytes, &installed("1.6.5", "1.6.0")).unwrap(), None);
        assert_eq!(select(&bytes, &installed("1.7.0", "1.6.0")).unwrap(), None);
        // Even when no entry targets its baseline.
        assert_eq!(select(&bytes, &installed("1.7.0", "1.7.0")).unwrap(), None);
    }

    #[test]
    fn an_unreachable_baseline_asks_for_a_new_msi_instead_of_downloading() {
        let error = select(&feed("1.6.5", &["1.6.0"]), &installed("1.5.9", "1.5.0")).unwrap_err();
        assert_eq!(
            error,
            t!(
                desktop_update::MSI_NO_PATCH_FOR_BASELINE,
                version = "1.6.5",
                baseline = "1.5.0"
            )
        );
    }

    #[test]
    fn rejects_entries_the_packager_would_not_write() {
        let here = installed("1.6.0", "1.6.0");
        let mutate = |f: &dyn Fn(&mut serde_json::Value)| {
            let mut value: serde_json::Value =
                serde_json::from_slice(&feed("1.6.5", &["1.6.0"])).unwrap();
            f(&mut value);
            select(&serde_json::to_vec(&value).unwrap(), &here)
        };
        assert!(mutate(&|_| {}).unwrap().is_some());
        let cases: [&dyn Fn(&mut serde_json::Value); 9] = [
            &|f| f["product_code"] = "{00000000-0000-0000-0000-000000000000}".into(),
            &|f| f["version"] = "1.6".into(),
            &|f| f["patches"][0]["file"] = "..\\Muster-1.6.5-from-1.6.0-x64.msp".into(),
            &|f| f["patches"][0]["file"] = "Muster-1.6.5-from-1.6.0-x64.msi".into(),
            &|f| f["patches"][0]["size"] = 0.into(),
            &|f| f["patches"][0]["size"] = (MAX_PATCH + 1).into(),
            &|f| f["patches"][0]["sha256"] = "zz".repeat(32).into(),
            &|f| f["patches"][0]["baseline"] = "1.6.5".into(),
            &|f| f["unexpected"] = true.into(),
        ];
        for case in cases {
            assert!(mutate(case).is_err());
        }
        // Two entries for one baseline are ambiguous.
        let doubled = mutate(&|f| {
            let entry = f["patches"][0].clone();
            f["patches"].as_array_mut().unwrap().push(entry);
        });
        assert!(doubled.is_err());
    }

    #[test]
    fn a_refused_patch_is_reported_until_a_newer_release() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let patch = select(&feed("1.6.5", &["1.6.0"]), &installed("1.6.0", "1.6.0"))
            .unwrap()
            .unwrap();
        assert_eq!(earlier_failure(dir.path(), &patch, now), None);
        std::fs::write(failure_marker(dir.path(), &patch), "1730\r\n").unwrap();
        let error = earlier_failure(dir.path(), &patch, now).unwrap();
        assert!(error.contains("1730"), "{error}");
        // However long ago.
        let later = now + Duration::from_secs(30 * 24 * 60 * 60);
        assert!(earlier_failure(dir.path(), &patch, later).is_some());
        let newer = select(&feed("1.6.6", &["1.6.0"]), &installed("1.6.0", "1.6.0"))
            .unwrap()
            .unwrap();
        assert_eq!(earlier_failure(dir.path(), &newer, now), None);
    }

    #[test]
    fn a_busy_windows_installer_holds_the_patch_back_for_a_while() {
        let dir = tempfile::tempdir().unwrap();
        let patch = select(&feed("1.6.5", &["1.6.0"]), &installed("1.6.0", "1.6.0"))
            .unwrap()
            .unwrap();
        let marker = failure_marker(dir.path(), &patch);
        std::fs::write(&marker, "1618\r\n").unwrap();
        let written = std::fs::metadata(&marker).unwrap().modified().unwrap();
        let busy = earlier_failure(dir.path(), &patch, written + Duration::from_secs(60));
        assert_eq!(busy, Some(t!(desktop_update::MSI_INSTALLER_BUSY)));
        assert_eq!(
            earlier_failure(dir.path(), &patch, written + BUSY_BACKOFF),
            None
        );
        // A clock set back does not hold the patch longer.
        assert_eq!(
            earlier_failure(dir.path(), &patch, written - Duration::from_secs(60)),
            None
        );
    }

    #[test]
    fn the_waiter_waits_for_this_app_then_patches_quietly_and_reopens_it() {
        let script = waiter_script(&Waiter {
            pid: 4242,
            app: Path::new(r"C:\Program Files\Muster\versions\managed\Muster.exe"),
            patch: Path::new(
                r"C:\Users\o'neil\AppData\Local\Muster\updates\Muster-1.6.5-from-1.6.0-x64.msp",
            ),
            log: Path::new(r"C:\Users\o'neil\AppData\Local\Muster\updates\p.log"),
            failed: Path::new(r"C:\Users\o'neil\AppData\Local\Muster\updates\p.failed"),
        });
        // However long the app takes to exit, the patch never runs under it.
        let wait = script.find("$gui.WaitForExit()").unwrap();
        let attempt = script.find("try {").unwrap();
        let patch = script.find("msiexec.exe").unwrap();
        let record = script.find("Set-Content -LiteralPath $failed").unwrap();
        let always = script.find("} finally {").unwrap();
        let reopen = script.find("Start-Process -FilePath $app").unwrap();
        assert!(wait < attempt && attempt < patch && patch < record);
        assert!(record < always && always < reopen);
        // The only exit is the last line: nothing skips reopening the app.
        assert_eq!(script.matches("exit").count(), 1);
        assert!(script.ends_with("}\nexit $code\n"), "{script}");
        assert!(script.contains("Get-Process -Id 4242"));
        assert!(script.contains("$gui.Path -eq $app"));
        assert!(script.contains("/qn /norestart"));
        assert!(!script.contains("/i ") && !script.contains("RunAs"));
        // Single quotes in a profile path are doubled, never terminate the literal.
        assert!(script.contains(r"'C:\Users\o''neil\AppData\Local\Muster\updates\p.log'"));
        // An applied patch clears the marker; anything else, 1618 included,
        // records its code.
        assert!(script.contains(
            "if (@(0,1641,3010) -contains $code) { Remove-Item -LiteralPath $patch, $failed"
        ));
    }

    #[test]
    fn encodes_powershell_commands_as_utf16_base64() {
        assert_eq!(encoded_command(""), "");
        assert_eq!(encoded_command("a"), "YQA=");
        assert_eq!(encoded_command("ab"), "YQBiAA==");
        assert_eq!(encoded_command("dir"), "ZABpAHIA");
    }
}
