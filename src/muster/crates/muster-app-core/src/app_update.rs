//! The phone update reminder (ADR 0021). A phone cannot replace its own app,
//! so Shared Rust only decides whether to remind: it asks where the
//! platform's packages are published whether a newer one exists, and shows a
//! dialog at most once per published version and local calendar day
//! (ADR 0021). The shell renders the dialog; "Update" opens the download
//! page.
//!
//! iOS reads the build number published next to its registered-device OTA
//! page. Android and HarmonyOS packages are assets of the product's GitHub
//! release (ADR 0021): their reminder lists the repository's releases and
//! compares the newest one carrying this platform's package with this app's
//! product version.
//!
//! HarmonyOS installs the package itself (ADR 0021): when the update site
//! holds a signed install manifest for that version, "Update" opens the
//! system's designated-device installer link for it, which downloads,
//! verifies and installs the HAP, instead of the release page, where a phone
//! cannot install it. An app cannot install a package itself.
//!
//! Neither answer is signed: the worst a forged one can do is show the
//! reminder, which only ever opens the OTA page, a release page of the
//! repository compiled in here, or the installer link for a manifest on the
//! update site compiled in here, which the system verifies against the
//! release signature.
use muster_i18n::t;
use muster_proto::app;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// Same host and release root as the desktop feed.
const OTA_HOST: &str = env!("MUSTER_OTA_HOST");
const OTA_PORT: u16 = 8443;
const IOS_VERSION_PATH: &str = "/muster/ios/version.json";
#[cfg(not(test))]
const IOS_PAGE: &str = concat!("https://", env!("MUSTER_OTA_HOST"), ":8443/muster/ios/");
#[cfg(test)]
const IOS_PAGE: &str = "https://ota.example.org:8443/muster/ios/";
const GITHUB_API_HOST: &str = "api.github.com";
const GITHUB_REPO: &str = "psyche08/Muster";
const RELEASES_PATH: &str = "/repos/psyche08/Muster/releases";
/// GitHub lists releases newest first, ten to a page here. The reminder reads
/// pages until one carries this platform's package, so a run of Mac-only
/// releases does not hide an older phone package, within
/// `MAX_RELEASE_PAGES` requests and `MAX_RELEASE_LIST` bytes in all.
const RELEASES_PER_PAGE: usize = 10;
const MAX_RELEASE_PAGES: usize = 5;
const NO_PACKAGE: &str = "no release carries this platform's package";
/// Launches and returns to the foreground within this time reuse the last
/// answer instead of asking the server again.
pub(crate) const CHECK_EVERY: Duration = Duration::from_secs(3600);
const MAX_VERSION_FILE: usize = 4096;
/// Ten releases measured 50 KiB in December 2026.
const MAX_RELEASE_LIST: usize = 1024 * 1024;
const RECORD: &str = "app-update.json";
/// Where the HarmonyOS install manifest and its HAP are mirrored (ADR 0021):
/// the update site on the standard HTTPS port, since the installer wants the
/// manifest, the package and the icon on one host named in the manifest, and
/// a GitHub asset URL redirects to another host.
#[cfg(not(test))]
const HARMONYOS_SITE_HOST: &str = env!("MUSTER_HARMONYOS_HOST");
#[cfg(test)]
const HARMONYOS_SITE_HOST: &str = "install.example.org";
const HARMONYOS_SITE_DIR: &str = "/muster/harmonyos/";
const HARMONYOS_BUNDLE: &str = "dev.linsheng.muster";
/// The installer's own limit for a manifest.
const MAX_MANIFEST: usize = 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Ios,
    Android,
    HarmonyOs,
}

impl Platform {
    /// The phone platform this build runs on; desktops update themselves
    /// (`desktop_update`) and have none.
    pub fn current() -> Option<Self> {
        if cfg!(target_os = "ios") {
            Some(Self::Ios)
        } else if cfg!(target_env = "ohos") {
            Some(Self::HarmonyOs)
        } else if cfg!(target_os = "android") {
            Some(Self::Android)
        } else {
            None
        }
    }
    /// The name of this platform's package among a GitHub release's assets
    /// (ADR 0021); iOS is not published there.
    pub fn asset_name(self, version: &str) -> Option<String> {
        match self {
            Self::Ios => None,
            Self::Android => Some(format!("Muster-{version}-android.apk")),
            Self::HarmonyOs => Some(format!("Muster-{version}-harmonyos.hap")),
        }
    }
}

/// Where the signed install manifest for a HarmonyOS version is published
/// (ADR 0021), beside its HAP on the update site.
fn harmonyos_manifest_path(version: &str) -> String {
    format!("{HARMONYOS_SITE_DIR}Muster-{version}-harmonyos.json5")
}

/// The link that has HarmonyOS download, verify and install the package a
/// manifest describes: `store://enterprise/manifest?url=` with the manifest's
/// URL encoded as `encodeURIComponent` would.
pub fn harmonyos_install_link(manifest_url: &str) -> String {
    const COMPONENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'\'')
        .remove(b'(')
        .remove(b')');
    format!(
        "store://enterprise/manifest?url={}",
        percent_encoding::utf8_percent_encode(manifest_url, COMPONENT)
    )
}

/// Whether `bytes` is the published manifest for this app at `version`: the
/// installer checks the signature, hashes and device list itself, so this
/// only keeps the link from being offered for a missing, unfinished or
/// mismatched file.
pub fn check_manifest(bytes: &[u8], version: &str) -> Result<(), String> {
    if bytes.len() > MAX_MANIFEST {
        return Err("install manifest too large".into());
    }
    // Editors and Java tools on Windows may lead with a UTF-8 BOM; the
    // publisher's check reads it the same way.
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let app = &value["app"];
    if app["bundleName"] != HARMONYOS_BUNDLE {
        return Err("install manifest names another app".into());
    }
    if app["versionName"] != version {
        return Err("install manifest is for another version".into());
    }
    if app["deployDomain"] != HARMONYOS_SITE_HOST {
        return Err("install manifest names another host".into());
    }
    if !value["sign"].as_str().is_some_and(|sign| !sign.is_empty()) {
        return Err("install manifest is not signed".into());
    }
    Ok(())
}

/// Where this installation came from, as the shell observed it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// The OTA page, a GitHub release package or a development build.
    #[default]
    Direct,
    /// TestFlight updates its own builds and its version is not published
    /// on the page: no reminder (ADR 0021).
    TestFlight,
}

impl Source {
    pub fn parse(source: &str) -> Self {
        match source {
            "testflight" => Self::TestFlight,
            _ => Self::Direct,
        }
    }
}

struct Install {
    version: String,
    source: Source,
}
static INSTALL: OnceLock<Install> = OnceLock::new();

/// The shell's version string and installation source, from its start
/// configuration. Called once, before the core starts.
pub fn configure(version: &str, source: &str) {
    let _ = INSTALL.set(Install {
        version: version.into(),
        source: Source::parse(source),
    });
}

/// The build number in a shell's version string, `"1.6.1 (189)"`: the
/// iOS `CFBundleVersion`, the Android or HarmonyOS `versionCode`.
pub fn own_build(version: &str) -> Option<u64> {
    let inner = version.trim().strip_suffix(')')?;
    let (_, build) = inner.rsplit_once('(')?;
    build.trim().parse().ok().filter(|&b| b > 0)
}

/// The product version in a shell's version string, `"1.6.1 (4)"`: what
/// Android and HarmonyOS compare with a GitHub release's tag.
pub fn own_version(version: &str) -> Option<[u64; 3]> {
    let name = version.trim();
    product_version(name.split_once(' ').map_or(name, |(name, _)| name))
}

/// `"1.6.2"` as numbers. Only digits and two dots, since a release's version
/// is also part of the page it opens.
fn product_version(version: &str) -> Option<[u64; 3]> {
    let mut parts = version.split('.').map(|part| {
        (!part.is_empty() && part.len() <= 9 && part.bytes().all(|b| b.is_ascii_digit()))
            .then(|| part.parse().ok())
            .flatten()
    });
    let number = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(number)
}

/// A newer package and where to get it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// The product version, for display; empty if the OTA page names none.
    pub version: String,
    /// The OTA page's build number, compared with this app's build. A
    /// GitHub release has none and is compared by product version.
    pub build: Option<u64>,
    /// The page the Update button opens, built from the addresses compiled
    /// in here.
    pub page: String,
    /// The HarmonyOS installer link the Update button opens instead, when
    /// the update site holds a manifest for this version (ADR 0021); the
    /// page is the fallback if the system cannot open it.
    pub install: Option<String>,
}

impl Release {
    /// What a reminder is counted against: the build on the OTA page, the
    /// product version on GitHub.
    fn key(&self) -> String {
        match self.build {
            Some(build) => format!("build {build}"),
            None => format!("v{}", self.version),
        }
    }

    fn is_newer_than(&self, own_build: Option<u64>, own_version: Option<[u64; 3]>) -> bool {
        match self.build {
            Some(build) => own_build.is_some_and(|own| build > own),
            None => product_version(&self.version)
                .zip(own_version)
                .is_some_and(|(published, own)| published > own),
        }
    }
}

/// What the iOS OTA page publishes: `{"build": 190, "version": "1.6.2"}`.
pub fn parse_release(bytes: &[u8]) -> Result<Release, String> {
    if bytes.len() > MAX_VERSION_FILE {
        return Err("version file too large".into());
    }
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let build = value["build"]
        .as_u64()
        .filter(|&b| b > 0)
        .ok_or("version file has no build number")?;
    // Display only; anything odd is dropped rather than shown.
    let version = value["version"]
        .as_str()
        .filter(|v| {
            !v.is_empty()
                && v.len() <= 32
                && v.chars()
                    .all(|c| c.is_ascii_alphanumeric() || ".-+".contains(c))
        })
        .unwrap_or_default()
        .to_owned();
    Ok(Release {
        version,
        build: Some(build),
        page: IOS_PAGE.into(),
        install: None,
    })
}

/// The newest published GitHub release, tagged `v<x.y.z>`, whose assets
/// include this platform's package, from one page of the repository's
/// release list. Drafts, prereleases and packages still uploading do not
/// count.
pub fn parse_github(bytes: &[u8], platform: Platform) -> Result<Release, String> {
    github_page(bytes, platform)?
        .0
        .ok_or_else(|| NO_PACKAGE.into())
}

/// `parse_github`'s answer for one page, and how many releases it listed.
fn github_page(bytes: &[u8], platform: Platform) -> Result<(Option<Release>, usize), String> {
    if bytes.len() > MAX_RELEASE_LIST {
        return Err("release list too large".into());
    }
    let releases: Vec<serde_json::Value> =
        serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut newest: Option<([u64; 3], &str)> = None;
    for release in &releases {
        if release["draft"] != false || release["prerelease"] != false {
            continue;
        }
        let Some(version) = release["tag_name"]
            .as_str()
            .and_then(|tag| tag.strip_prefix('v'))
        else {
            continue;
        };
        let (Some(number), Some(asset)) = (product_version(version), platform.asset_name(version))
        else {
            continue;
        };
        let carries = release["assets"].as_array().is_some_and(|assets| {
            assets
                .iter()
                .any(|a| a["name"] == asset.as_str() && a["state"] == "uploaded")
        });
        if carries && newest.is_none_or(|(n, _)| number > n) {
            newest = Some((number, version));
        }
    }
    let release = newest.map(|(_, version)| Release {
        version: version.into(),
        build: None,
        page: format!("https://github.com/{GITHUB_REPO}/releases/tag/v{version}"),
        install: None,
    });
    Ok((release, releases.len()))
}

/// Reads release pages, newest first, until one carries this platform's
/// package. `fetch_page(page, budget)` returns a page of at most `budget`
/// bytes. Stops at the last page, after `MAX_RELEASE_PAGES` pages, or once
/// `MAX_RELEASE_LIST` bytes have been read.
async fn newest_on_github<F, Fut>(platform: Platform, mut fetch_page: F) -> Result<Release, String>
where
    F: FnMut(usize, usize) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<u8>, String>>,
{
    let mut budget = MAX_RELEASE_LIST;
    for page in 1..=MAX_RELEASE_PAGES {
        let data = fetch_page(page, budget).await?;
        budget = budget.saturating_sub(data.len());
        let (found, listed) = github_page(&data, platform)?;
        if let Some(release) = found {
            return Ok(release);
        }
        if listed < RELEASES_PER_PAGE || budget == 0 {
            break;
        }
    }
    Err(NO_PACKAGE.into())
}

/// What persists between launches: the local day a reminder was last shown,
/// the releases reminded of that day (`Release::key`), and when the server
/// was last asked (seconds since the Unix epoch).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub shown_day: Option<i64>,
    /// None in a record written before reminders were counted per release
    /// (ADR 0021): that day's reminder counts for every release.
    pub shown_releases: Option<Vec<String>>,
    pub checked_at: Option<u64>,
}

/// More releases than are ever published in a day; keeps the record small.
const MAX_SHOWN_RELEASES: usize = 16;

impl Record {
    fn load(dir: &Path) -> Self {
        let Ok(bytes) = std::fs::read(dir.join(RECORD)) else {
            return Self::default();
        };
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
        Self {
            shown_day: value["shown_day"].as_i64(),
            shown_releases: value["shown_releases"].as_array().map(|keys| {
                keys.iter()
                    .filter_map(|key| key.as_str().map(str::to_owned))
                    .collect()
            }),
            checked_at: value["checked_at"].as_u64(),
        }
    }
    fn save(&self, dir: &Path) -> std::io::Result<()> {
        use std::io::Write as _;
        std::fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(
            serde_json::json!({
                "shown_day": self.shown_day,
                "shown_releases": self.shown_releases,
                "checked_at": self.checked_at,
            })
            .to_string()
            .as_bytes(),
        )?;
        temp.persist(dir.join(RECORD))?;
        Ok(())
    }
}

/// The number of the local calendar day `unix_secs` falls on.
pub fn local_day(unix_secs: i64) -> i64 {
    (unix_secs + utc_offset(unix_secs)).div_euclid(86_400)
}

#[cfg(unix)]
fn utc_offset(unix_secs: i64) -> i64 {
    let time = unix_secs as libc::time_t;
    // SAFETY: `tm` is plain C data, for which all-zero bytes are valid.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: the reentrant call reads only `time` and writes only `tm`.
    if unsafe { libc::localtime_r(&time, &mut tm) }.is_null() {
        0
    } else {
        tm.tm_gmtoff as i64
    }
}
#[cfg(not(unix))]
fn utc_offset(_: i64) -> i64 {
    0
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The reminder's state in the core.
#[derive(Debug, Default)]
pub(crate) struct Reminder {
    pub platform: Option<Platform>,
    pub source: Source,
    pub own_build: Option<u64>,
    pub own_version: Option<[u64; 3]>,
    pub dir: PathBuf,
    pub record: Record,
    pub checking: bool,
    /// The release the open dialog is about.
    pub shown: Option<Release>,
    /// For each installer link the Update button opened, by effect id, the
    /// release page to open if the system cannot open it (ADR 0021).
    pub fallbacks: std::collections::HashMap<u64, String>,
}

/// What the Update button opens, and the release page to open if the system
/// cannot open an installer link.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Open {
    pub url: String,
    pub fallback: Option<String>,
}

impl Reminder {
    /// Only an embedded (phone) core on a phone platform reminds.
    pub fn load(dir: &Path, embedded: bool) -> Self {
        let install = INSTALL.get();
        Self {
            platform: Platform::current().filter(|_| embedded),
            source: install.map_or_else(Source::default, |i| i.source),
            own_build: install.and_then(|i| own_build(&i.version)),
            own_version: install.and_then(|i| own_version(&i.version)),
            dir: dir.into(),
            record: Record::load(dir),
            ..Default::default()
        }
    }

    /// Whether to ask the server now: at most once an hour, also after a
    /// reminder today, since a release published later that day gets its
    /// own reminder (ADR 0021).
    pub fn should_check(&self, now: u64) -> bool {
        let recent = self.record.checked_at.is_some_and(|at| {
            // A clock set back does not stop checks for good.
            at <= now && now - at < CHECK_EVERY.as_secs()
        });
        // What the platform's answer is compared with must be known.
        let comparable = match self.platform {
            Some(Platform::Ios) => self.own_build.is_some(),
            Some(Platform::Android | Platform::HarmonyOs) => self.own_version.is_some(),
            None => false,
        };
        comparable
            && self.source != Source::TestFlight
            && !self.checking
            && self.shown.is_none()
            && !recent
    }

    pub fn begin_check(&mut self, now: u64) {
        self.checking = true;
        self.record.checked_at = Some(now);
        self.persist();
    }

    /// The server's answer. Shows the reminder if the published package is
    /// newer and none was shown about it today; returns whether it did.
    pub fn checked(&mut self, result: Result<Release, String>, today: i64) -> bool {
        self.checking = false;
        let release = match result {
            Ok(release) => release,
            Err(e) => {
                log::info!("update reminder: no newer package found: {e}");
                return false;
            }
        };
        let newer = release.is_newer_than(self.own_build, self.own_version);
        let key = release.key();
        let shown_today = self.record.shown_day == Some(today)
            && self
                .record
                .shown_releases
                .as_ref()
                .is_none_or(|shown| shown.contains(&key));
        if !newer || shown_today || self.shown.is_some() {
            return false;
        }
        // Counted when shown, so a dialog the app was killed under does not
        // come back the same day. Every release shown that day is kept, so
        // one that is newest again later that day stays quiet.
        if self.record.shown_day != Some(today) {
            self.record.shown_releases = Some(Vec::new());
        }
        self.record.shown_day = Some(today);
        let shown = self.record.shown_releases.get_or_insert_default();
        if shown.len() >= MAX_SHOWN_RELEASES {
            shown.remove(0);
        }
        shown.push(key);
        self.persist();
        self.shown = Some(release);
        true
    }

    /// The person's choice; what to open, if they chose to update: the
    /// HarmonyOS installer link when there is one, with the release page as
    /// its fallback, or else the page.
    pub fn answer(&mut self, action: app::app_update_action::Action) -> Option<Open> {
        let release = self.shown.take()?;
        match action {
            app::app_update_action::Action::Open => Some(match release.install {
                Some(link) => Open {
                    url: link,
                    fallback: Some(release.page),
                },
                None => Open {
                    url: release.page,
                    fallback: None,
                },
            }),
            app::app_update_action::Action::Later => None,
        }
    }

    /// Keeps the release page for the installer link opened by `effect`.
    pub fn opening(&mut self, effect: u64, fallback: String) {
        self.fallbacks.insert(effect, fallback);
    }

    /// Whether the system opened the installer link that `effect` opened;
    /// the release page to open instead if it did not.
    pub fn install_opened(&mut self, effect: u64, ok: bool) -> Option<String> {
        let page = self.fallbacks.remove(&effect);
        if ok { None } else { page }
    }

    pub fn prompt(&self) -> Option<app::AppUpdatePrompt> {
        let release = self.shown.as_ref()?;
        let version = match (release.build, release.version.is_empty()) {
            (Some(build), true) => t!(app_update::BUILD, build = build),
            (Some(build), false) => format!("{} ({build})", release.version),
            (None, _) => release.version.clone(),
        };
        // The system's installer asks again before it installs.
        let message = match release.install {
            Some(_) => t!(app_update::INSTALL_MESSAGE, version = version),
            None => t!(app_update::MESSAGE, version = version),
        };
        Some(app::AppUpdatePrompt {
            title: t!(app_update::TITLE),
            message,
            open_label: t!(app_update::OPEN),
            later_label: t!(app_update::LATER),
        })
    }

    fn persist(&self) {
        if let Err(e) = self.record.save(&self.dir) {
            log::warn!("update reminder: could not save its record: {e}");
        }
    }
}

/// Asks where the platform's packages are published, over DoH and verified
/// HTTPS like the desktop feed: no system DNS, proxy or redirect.
/// `own_version` is this app's, so the HarmonyOS install manifest is asked
/// for only when the release is newer.
pub async fn fetch(platform: Platform, own_version: Option<[u64; 3]>) -> Result<Release, String> {
    match platform {
        Platform::Ios => {
            let data = get(OTA_HOST, OTA_PORT, IOS_VERSION_PATH, MAX_VERSION_FILE).await?;
            parse_release(&data)
        }
        Platform::Android | Platform::HarmonyOs => {
            let release = newest_on_github(platform, |page, budget| {
                let path = format!("{RELEASES_PATH}?per_page={RELEASES_PER_PAGE}&page={page}");
                async move { get(GITHUB_API_HOST, 443, &path, budget).await }
            })
            .await?;
            // The site is asked only about a version this phone lacks.
            if platform != Platform::HarmonyOs
                || HARMONYOS_SITE_HOST.is_empty()
                || !release.is_newer_than(None, own_version)
            {
                return Ok(release);
            }
            Ok(with_installer(release, |path| async move {
                get(HARMONYOS_SITE_HOST, 443, &path, MAX_MANIFEST).await
            })
            .await)
        }
    }
}

/// Adds the HarmonyOS installer link when the update site holds a usable
/// manifest for the release (ADR 0021); without one the Update button opens
/// the release page as before.
async fn with_installer<F, Fut>(mut release: Release, fetch_manifest: F) -> Release
where
    F: FnOnce(String) -> Fut,
    Fut: std::future::Future<Output = Result<Vec<u8>, String>>,
{
    let path = harmonyos_manifest_path(&release.version);
    let manifest = fetch_manifest(path.clone())
        .await
        .and_then(|bytes| check_manifest(&bytes, &release.version));
    match manifest {
        Ok(()) => {
            let url = format!("https://{HARMONYOS_SITE_HOST}{path}");
            release.install = Some(harmonyos_install_link(&url));
        }
        Err(e) => log::info!(
            "update reminder: no install manifest for {}: {e}",
            release.version
        ),
    }
    release
}

async fn get(host: &str, port: u16, path: &str, limit: usize) -> Result<Vec<u8>, String> {
    if host.is_empty() {
        return Err("MUSTER_OTA_HOST".into());
    }
    let addresses = muster_net::doh::resolve(host, port)
        .await
        .map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .https_only(true)
        .dns_resolver(std::sync::Arc::new(NoSystemDns))
        .resolve_to_addrs(host, &addresses)
        .redirect(reqwest::redirect::Policy::none())
        // GitHub's API refuses requests without one.
        .user_agent("Muster")
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let mut response = client
        .get(format!("https://{host}:{port}{path}"))
        .header("Accept", "application/vnd.github+json, application/json")
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(format!("{host} returned {}", response.status()));
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if data.len() + chunk.len() > limit {
            return Err(format!("answer from {host} too large"));
        }
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

struct NoSystemDns;
impl reqwest::dns::Resolve for NoSystemDns {
    fn resolve(&self, _: reqwest::dns::Name) -> reqwest::dns::Resolving {
        Box::pin(async { Err(std::io::Error::other("system DNS disabled").into()) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use app::app_update_action::Action;

    fn phone(dir: &Path) -> Reminder {
        Reminder {
            platform: Some(Platform::Ios),
            own_build: Some(189),
            dir: dir.into(),
            record: Record::load(dir),
            ..Default::default()
        }
    }

    fn release(build: u64) -> Result<Release, String> {
        Ok(Release {
            version: "1.6.2".into(),
            build: Some(build),
            page: IOS_PAGE.into(),
            install: None,
        })
    }

    fn android(dir: &Path) -> Reminder {
        Reminder {
            platform: Some(Platform::Android),
            own_build: Some(4),
            own_version: Some([1, 6, 1]),
            ..phone(dir)
        }
    }

    /// Tag, draft, prerelease, and the assets' names and states.
    type Fixture<'a> = (&'a str, bool, bool, &'a [(&'a str, &'a str)]);

    /// A release list shaped like GitHub's, with synthetic releases.
    fn github(releases: &[Fixture]) -> Vec<u8> {
        let list: Vec<_> = releases
            .iter()
            .map(|(tag, draft, prerelease, assets)| {
                serde_json::json!({
                    "tag_name": tag,
                    "draft": draft,
                    "prerelease": prerelease,
                    "html_url": "https://example.invalid/elsewhere",
                    "body": "notes",
                    "assets": assets.iter().map(|(name, state)| serde_json::json!({
                        "name": name,
                        "state": state,
                        "browser_download_url": "https://example.invalid/file",
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        serde_json::to_vec(&list).unwrap()
    }

    #[test]
    fn reads_the_build_from_the_shell_version() {
        assert_eq!(own_build("1.6.1 (189)"), Some(189));
        assert_eq!(own_build(" 1.6.1 (50) "), Some(50));
        assert_eq!(own_build("1.6.1"), None);
        assert_eq!(own_build("1.6.1 (dev)"), None);
        assert_eq!(own_build("1.6.1 (0)"), None);
        assert_eq!(own_version("1.6.1 (4)"), Some([1, 6, 1]));
        assert_eq!(own_version(" 1.10.0 "), Some([1, 10, 0]));
        assert_eq!(own_version("1.6 (4)"), None);
        assert_eq!(own_version("1.6.1.2 (4)"), None);
        assert_eq!(own_version("+1.6.1 (4)"), None);
        assert_eq!(own_version("dev"), None);
    }

    #[test]
    fn parses_the_published_version_file() {
        assert_eq!(
            parse_release(br#"{"build":190,"version":"1.6.2"}"#),
            Ok(Release {
                version: "1.6.2".into(),
                build: Some(190),
                page: IOS_PAGE.into(),
                install: None,
            })
        );
        // A version that is not a plain version string is not displayed.
        assert_eq!(
            parse_release(br#"{"build":190,"version":"<b>evil</b>"}"#)
                .unwrap()
                .version,
            ""
        );
        assert!(parse_release(br#"{"version":"1.6.2"}"#).is_err());
        assert!(parse_release(br#"{"build":0}"#).is_err());
        assert!(parse_release(b"not json").is_err());
        assert!(parse_release(&vec![b' '; MAX_VERSION_FILE + 1]).is_err());
    }

    #[test]
    fn finds_the_newest_github_release_carrying_the_package() {
        let list = github(&[
            // Not published yet, or not for everyone.
            (
                "v9.0.0",
                true,
                false,
                &[("Muster-9.0.0-android.apk", "uploaded")],
            ),
            (
                "v8.0.0",
                false,
                true,
                &[("Muster-8.0.0-android.apk", "uploaded")],
            ),
            // A Mac-only release, then one whose HAP is still uploading.
            (
                "v1.6.4",
                false,
                false,
                &[("Muster-1.6.4-macos-arm64.zip", "uploaded")],
            ),
            (
                "v1.6.3",
                false,
                false,
                &[
                    ("Muster-1.6.3-android.apk", "uploaded"),
                    ("Muster-1.6.3-harmonyos.hap", "starter"),
                ],
            ),
            // Tags that are not plain product versions are skipped.
            (
                "v1.7.0-rc1",
                false,
                false,
                &[("Muster-1.7.0-rc1-android.apk", "uploaded")],
            ),
            (
                "v+1.8.0",
                false,
                false,
                &[("Muster-+1.8.0-android.apk", "uploaded")],
            ),
            (
                "1.9.0",
                false,
                false,
                &[("Muster-1.9.0-android.apk", "uploaded")],
            ),
            // Listed out of order: the highest version wins.
            (
                "v1.6.10",
                false,
                false,
                &[("Muster-1.6.10-harmonyos.hap", "uploaded")],
            ),
            (
                "v1.6.2",
                false,
                false,
                &[("Muster-1.6.2-harmonyos.hap", "uploaded")],
            ),
        ]);
        assert_eq!(
            parse_github(&list, Platform::Android),
            Ok(Release {
                version: "1.6.3".into(),
                build: None,
                page: "https://github.com/psyche08/Muster/releases/tag/v1.6.3".into(),
                install: None,
            })
        );
        assert_eq!(
            parse_github(&list, Platform::HarmonyOs).unwrap().page,
            "https://github.com/psyche08/Muster/releases/tag/v1.6.10"
        );
        assert!(parse_github(&list, Platform::Ios).is_err());
        let mac_only = github(&[("v1.6.4", false, false, &[("SHA256SUMS", "uploaded")])]);
        assert!(parse_github(&mac_only, Platform::Android).is_err());
        assert!(
            parse_github(
                br#"{"message":"API rate limit exceeded"}"#,
                Platform::Android
            )
            .is_err()
        );
        assert!(parse_github(&vec![b' '; MAX_RELEASE_LIST + 1], Platform::Android).is_err());
    }

    #[tokio::test]
    async fn pages_past_releases_without_the_package() {
        let mac_only = |from: usize, count: usize| -> Vec<u8> {
            let tags: Vec<_> = (from..from + count).map(|n| format!("v1.9.{n}")).collect();
            let list: Vec<Fixture> = tags
                .iter()
                .map(|tag| (tag.as_str(), false, false, &[][..]))
                .collect();
            github(&list)
        };
        let android = github(&[(
            "v1.5.0",
            false,
            false,
            &[("Muster-1.5.0-android.apk", "uploaded")],
        )]);
        let requests = std::cell::RefCell::new(Vec::new());
        // Two full pages of Mac-only hotfixes, then the phone package.
        let found = newest_on_github(Platform::Android, |page, budget| {
            requests.borrow_mut().push((page, budget));
            let data = match page {
                1 => mac_only(20, RELEASES_PER_PAGE),
                2 => mac_only(10, RELEASES_PER_PAGE),
                _ => android.clone(),
            };
            async move { Ok(data) }
        })
        .await;
        assert_eq!(found.unwrap().version, "1.5.0");
        let requests = requests.into_inner();
        assert_eq!(requests.iter().map(|r| r.0).collect::<Vec<_>>(), [1, 2, 3]);
        assert_eq!(requests[0].1, MAX_RELEASE_LIST);
        assert!(requests[2].1 < requests[1].1, "pages share one byte budget");

        // A short page is the last one.
        let mut pages = 0;
        let last = newest_on_github(Platform::Android, |_, _| {
            pages += 1;
            let data = mac_only(0, 3);
            async move { Ok(data) }
        })
        .await;
        assert_eq!(last, Err(NO_PACKAGE.into()));
        assert_eq!(pages, 1);

        // Never more than the page limit, and a failed page is the answer.
        let mut pages = 0;
        let capped = newest_on_github(Platform::Android, |_, _| {
            pages += 1;
            let data = mac_only(0, RELEASES_PER_PAGE);
            async move { Ok(data) }
        })
        .await;
        assert_eq!(capped, Err(NO_PACKAGE.into()));
        assert_eq!(pages, MAX_RELEASE_PAGES);
        let failed =
            newest_on_github(Platform::Android, |_, _| async { Err("403".to_string()) }).await;
        assert_eq!(failed, Err("403".into()));
    }

    #[test]
    fn android_compares_product_versions_and_opens_the_release() {
        let dir = tempfile::tempdir().unwrap();
        let now = 1_800_000_000;
        let today = local_day(now as i64);
        let github_release = |version: &str| {
            let tag = format!("v{version}");
            let asset = format!("Muster-{version}-android.apk");
            parse_github(
                &github(&[(&tag, false, false, &[(&asset, "uploaded")])]),
                Platform::Android,
            )
        };
        let mut reminder = android(dir.path());
        assert!(reminder.should_check(now));
        reminder.begin_check(now);
        // The installed version, or an older one: nothing to say.
        assert!(!reminder.checked(github_release("1.6.1"), today));
        assert!(!reminder.checked(github_release("1.5.9"), today));
        assert!(reminder.checked(github_release("1.6.2"), today));
        let prompt = reminder.prompt().unwrap();
        assert!(prompt.message.contains("1.6.2"));
        assert!(!prompt.message.contains('('), "no build number to show");
        assert_eq!(
            reminder
                .answer(Action::Open)
                .map(|open| open.url)
                .as_deref(),
            Some("https://github.com/psyche08/Muster/releases/tag/v1.6.2")
        );
        // Without a product version there is nothing to compare with.
        let unknown = Reminder {
            own_version: None,
            ..android(dir.path())
        };
        assert!(!unknown.should_check(now + 2 * 86_400));
    }

    #[test]
    fn reminds_of_each_newer_build_at_most_once_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let now = 1_800_000_000;
        let today = local_day(now as i64);
        let mut reminder = phone(dir.path());
        assert!(reminder.should_check(now));
        reminder.begin_check(now);
        assert!(!reminder.should_check(now), "one check at a time");
        // The same build: nothing to say.
        assert!(!reminder.checked(release(189), today));
        assert!(reminder.prompt().is_none());
        // Within the hour a launch does not ask the server again.
        assert!(!reminder.should_check(now + 600));
        let later = now + CHECK_EVERY.as_secs();
        assert!(reminder.should_check(later));
        reminder.begin_check(later);
        assert!(reminder.checked(release(190), today));
        let prompt = reminder.prompt().unwrap();
        assert!(prompt.message.contains("1.6.2 (190)"));
        assert!(
            !reminder.should_check(later + 2 * CHECK_EVERY.as_secs()),
            "not while it is open"
        );
        assert_eq!(reminder.answer(Action::Later), None);
        assert!(reminder.prompt().is_none());
        // Shown today: that build is not shown again today, even after the
        // app restarts, but the hourly check goes on.
        let mut restarted = phone(dir.path());
        let evening = later + 6 * 3600;
        assert!(restarted.should_check(evening));
        restarted.begin_check(evening);
        assert!(!restarted.checked(release(190), today));
        // A build published later the same day gets its own reminder, once.
        assert!(restarted.checked(release(191), today));
        assert_eq!(
            restarted
                .answer(Action::Open)
                .map(|open| open.url)
                .as_deref(),
            Some(IOS_PAGE)
        );
        // A choice without a dialog opens nothing.
        assert_eq!(restarted.answer(Action::Open), None);
        assert!(!restarted.checked(release(191), today));
        assert!(!phone(dir.path()).checked(release(191), today));
        // Tomorrow the same build is shown again.
        let mut tomorrow = phone(dir.path());
        assert!(tomorrow.checked(release(191), today + 1));
    }

    #[test]
    fn product_versions_are_counted_apart_on_github() {
        let dir = tempfile::tempdir().unwrap();
        let today = local_day(1_800_000_000);
        let github_release = |version: &str| {
            Ok(Release {
                version: version.into(),
                build: None,
                page: format!("https://github.com/{GITHUB_REPO}/releases/tag/v{version}"),
                install: None,
            })
        };
        let mut reminder = android(dir.path());
        assert!(reminder.checked(github_release("1.6.2"), today));
        reminder.answer(Action::Later);
        assert!(!reminder.checked(github_release("1.6.2"), today));
        assert!(reminder.checked(github_release("1.6.3"), today));
        reminder.answer(Action::Later);
        assert!(!android(dir.path()).checked(github_release("1.6.3"), today));
        // 1.6.3 withdrawn: 1.6.2 is newest again, and was shown today.
        assert!(!reminder.checked(github_release("1.6.2"), today));
        assert_eq!(
            Record::load(dir.path()).shown_releases,
            Some(vec!["v1.6.2".to_string(), "v1.6.3".to_string()])
        );
        // The next day starts a new list.
        assert!(reminder.checked(github_release("1.6.3"), today + 1));
        reminder.answer(Action::Later);
        assert_eq!(
            Record::load(dir.path()).shown_releases,
            Some(vec!["v1.6.3".to_string()])
        );
        // The list stays bounded.
        for patch in 4..40 {
            assert!(reminder.checked(github_release(&format!("1.6.{patch}")), today + 1));
            reminder.answer(Action::Later);
        }
        let record = Record::load(dir.path());
        let shown = record.shown_releases.unwrap();
        assert_eq!(shown.len(), MAX_SHOWN_RELEASES);
        assert_eq!(shown.last().map(String::as_str), Some("v1.6.39"));
    }

    #[test]
    fn a_record_from_before_per_release_counting_holds_that_day() {
        let dir = tempfile::tempdir().unwrap();
        let today = local_day(1_800_000_000);
        std::fs::write(
            dir.path().join(RECORD),
            format!(r#"{{"shown_day":{today},"checked_at":1800000000}}"#),
        )
        .unwrap();
        let record = Record::load(dir.path());
        assert_eq!(record.shown_day, Some(today));
        assert_eq!(record.shown_releases, None);
        let mut reminder = phone(dir.path());
        assert!(!reminder.checked(release(190), today));
        assert!(reminder.checked(release(190), today + 1));
    }

    #[test]
    fn testflight_desktops_and_unknown_builds_never_remind() {
        let dir = tempfile::tempdir().unwrap();
        let now = 1_800_000_000;
        let testflight = Reminder {
            source: Source::TestFlight,
            ..phone(dir.path())
        };
        assert!(!testflight.should_check(now));
        let desktop = Reminder {
            platform: None,
            ..phone(dir.path())
        };
        assert!(!desktop.should_check(now));
        let unknown = Reminder {
            own_build: None,
            ..phone(dir.path())
        };
        assert!(!unknown.should_check(now));
        assert_eq!(Source::parse("testflight"), Source::TestFlight);
        assert_eq!(Source::parse("ota"), Source::Direct);
        assert_eq!(Source::parse(""), Source::Direct);
    }

    #[test]
    fn a_failed_check_or_a_clock_set_back_does_not_stop_later_checks() {
        let dir = tempfile::tempdir().unwrap();
        let now = 1_800_000_000;
        let today = local_day(now as i64);
        let mut reminder = phone(dir.path());
        reminder.begin_check(now);
        assert!(!reminder.checked(Err("offline".into()), today));
        assert!(!reminder.checking);
        assert!(reminder.should_check(now - 86_400));
        assert!(reminder.should_check(now + CHECK_EVERY.as_secs()));
    }

    #[test]
    fn days_follow_the_local_calendar() {
        let noon_utc = 1_800_000_000 - 1_800_000_000 % 86_400 + 12 * 3600;
        let day = local_day(noon_utc);
        // Every zone is within 14 hours of UTC: noon UTC is the UTC day or
        // a neighbour, and a day later is the next local day.
        assert!((day - noon_utc / 86_400).abs() <= 1);
        assert_eq!(local_day(noon_utc + 86_400), day + 1);
    }

    /// A manifest shaped like the one `harmonyos-manifest.py` writes, signed
    /// with a stand-in signature.
    fn manifest(version: &str, edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
        let mut value = serde_json::json!({
            "app": {
                "bundleName": HARMONYOS_BUNDLE,
                "bundleType": "app",
                "versionCode": 58,
                "versionName": version,
                "label": "Muster",
                "deployDomain": HARMONYOS_SITE_HOST,
                "modules": [{"name": "entry", "type": "entry"}],
            },
            "sign": "c2lnbmF0dXJl",
        });
        edit(&mut value);
        serde_json::to_vec(&value).unwrap()
    }

    #[test]
    fn the_installer_link_encodes_the_manifest_url_like_encode_uri_component() {
        assert_eq!(
            harmonyos_install_link(&format!(
                "https://{HARMONYOS_SITE_HOST}{}",
                harmonyos_manifest_path("1.9.3")
            )),
            "store://enterprise/manifest?url=https%3A%2F%2Finstall.example.org%2Fmuster%2Fharmonyos%2FMuster-1.9.3-harmonyos.json5"
        );
        // What encodeURIComponent leaves alone, and what it encodes.
        assert_eq!(
            harmonyos_install_link("a b!~*()'\x3b/?:@&=+$,#\u{e9}"),
            "store://enterprise/manifest?url=a%20b!~*()'%3B%2F%3F%3A%40%26%3D%2B%24%2C%23%C3%A9"
        );
    }

    #[test]
    fn only_a_signed_manifest_for_this_app_and_version_is_offered() {
        assert_eq!(check_manifest(&manifest("1.9.3", |_| {}), "1.9.3"), Ok(()));
        let with_bom = [b"\xef\xbb\xbf".as_slice(), &manifest("1.9.3", |_| {})].concat();
        assert_eq!(check_manifest(&with_bom, "1.9.3"), Ok(()));
        let refused = [
            manifest("1.9.2", |_| {}),
            manifest("1.9.3", |m| {
                m["app"]["bundleName"] = "com.example.other".into()
            }),
            manifest("1.9.3", |m| {
                m["app"]["deployDomain"] = "example.invalid".into()
            }),
            manifest("1.9.3", |m| m["sign"] = "".into()),
            manifest("1.9.3", |m| {
                m.as_object_mut().unwrap().remove("sign");
            }),
            // JSON5 that is not JSON is not read.
            b"{app: {versionName: '1.9.3'}, sign: 'x',}".to_vec(),
            vec![b' '; MAX_MANIFEST + 1],
        ];
        for bytes in refused {
            assert!(check_manifest(&bytes, "1.9.3").is_err());
        }
    }

    #[tokio::test]
    async fn the_update_site_manifest_adds_the_installer_link() {
        let github = |version: &str| Release {
            version: version.into(),
            build: None,
            page: format!("https://github.com/{GITHUB_REPO}/releases/tag/v{version}"),
            install: None,
        };
        let asked = std::sync::Mutex::new(Vec::new());
        let release = with_installer(github("1.9.3"), |path| {
            asked.lock().unwrap().push(path);
            async { Ok(manifest("1.9.3", |_| {})) }
        })
        .await;
        assert_eq!(
            *asked.lock().unwrap(),
            ["/muster/harmonyos/Muster-1.9.3-harmonyos.json5"]
        );
        assert_eq!(
            release.install.as_deref(),
            Some(
                "store://enterprise/manifest?url=https%3A%2F%2Finstall.example.org%2Fmuster%2Fharmonyos%2FMuster-1.9.3-harmonyos.json5"
            )
        );
        assert_eq!(release.page, github("1.9.3").page);
        // Missing, or for another version: the release page alone.
        let missing = with_installer(github("1.9.3"), |_| async {
            Err::<Vec<u8>, _>("install.example.org returned 404 Not Found".to_string())
        })
        .await;
        assert_eq!(missing, github("1.9.3"));
        let stale =
            with_installer(github("1.9.3"), |_| async { Ok(manifest("1.9.2", |_| {})) }).await;
        assert_eq!(stale, github("1.9.3"));
    }

    #[test]
    fn update_opens_the_installer_and_falls_back_to_the_release_page() {
        let dir = tempfile::tempdir().unwrap();
        let today = local_day(1_800_000_000);
        let mut reminder = Reminder {
            platform: Some(Platform::HarmonyOs),
            ..android(dir.path())
        };
        let page = "https://github.com/psyche08/Muster/releases/tag/v1.6.2";
        let release = |version: &str| {
            Ok(Release {
                version: version.into(),
                build: None,
                page: page.into(),
                install: Some("store://enterprise/manifest?url=x".into()),
            })
        };
        let link = "store://enterprise/manifest?url=x";
        assert!(reminder.checked(release("1.6.2"), today));
        assert_eq!(
            reminder.answer(Action::Open),
            Some(Open {
                url: link.into(),
                fallback: Some(page.into()),
            })
        );
        reminder.opening(1, page.into());
        assert_eq!(reminder.install_opened(1, false).as_deref(), Some(page));
        assert_eq!(reminder.install_opened(1, false), None);
        // Opened: nothing else; Later opens nothing.
        assert!(reminder.checked(release("1.6.3"), today));
        reminder.answer(Action::Open);
        reminder.opening(2, page.into());
        assert_eq!(reminder.install_opened(2, true), None);
        assert!(reminder.fallbacks.is_empty());
        assert!(reminder.checked(release("1.6.4"), today));
        assert_eq!(reminder.answer(Action::Later), None);
        // A dialog without an installer link opens the page alone.
        let page_only = Release {
            version: "1.6.5".into(),
            build: None,
            page: page.into(),
            install: None,
        };
        assert!(reminder.checked(Ok(page_only), today));
        assert_eq!(
            reminder.answer(Action::Open),
            Some(Open {
                url: page.into(),
                fallback: None,
            })
        );
        // Each installer link keeps its own page, whichever answers first.
        reminder.opening(3, "page 3".into());
        reminder.opening(4, "page 4".into());
        assert_eq!(reminder.install_opened(4, true), None);
        assert_eq!(reminder.install_opened(3, false).as_deref(), Some("page 3"));
        assert!(reminder.fallbacks.is_empty());
    }

    #[test]
    fn packages_are_named_per_platform() {
        assert_eq!(
            Platform::Android.asset_name("1.6.2").as_deref(),
            Some("Muster-1.6.2-android.apk")
        );
        assert_eq!(
            Platform::HarmonyOs.asset_name("1.6.2").as_deref(),
            Some("Muster-1.6.2-harmonyos.hap")
        );
        assert_eq!(Platform::Ios.asset_name("1.6.2"), None);
        assert_eq!(parse_release(br#"{"build":190}"#).unwrap().page, IOS_PAGE);
    }
}
