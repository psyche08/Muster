//! The phone update reminder (ADR 0417). A phone cannot replace its own app,
//! so Shared Rust only decides whether to remind: it asks where the
//! platform's packages are published whether a newer one exists, and shows a
//! dialog at most once per local calendar day. The shell renders the dialog;
//! "Update" opens the download page.
//!
//! iOS reads the build number published next to its registered-device OTA
//! page. Android and HarmonyOS packages are assets of the product's GitHub
//! release (ADR 0419): their reminder lists the repository's releases and
//! compares the newest one carrying this platform's package with this app's
//! product version.
//!
//! Neither answer is signed: the worst a forged one can do is show the
//! reminder, which only ever opens the OTA page or a release page of the
//! repository compiled in here.
use muster_i18n::t;
use muster_proto::app;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

/// Same host and release root as the desktop feed.
const OTA_HOST: &str = "linsheng.dev";
const OTA_PORT: u16 = 8443;
const IOS_VERSION_PATH: &str = "/muster/ios/version.json";
const IOS_PAGE: &str = "https://linsheng.dev:8443/muster/ios/";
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
    /// (ADR 0419); iOS is not published there.
    pub fn asset_name(self, version: &str) -> Option<String> {
        match self {
            Self::Ios => None,
            Self::Android => Some(format!("Muster-{version}-android.apk")),
            Self::HarmonyOs => Some(format!("Muster-{version}-harmonyos.hap")),
        }
    }
}

/// Where this installation came from, as the shell observed it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// The OTA page, a GitHub release package or a development build.
    #[default]
    Direct,
    /// TestFlight updates its own builds and its version is not published
    /// on the page: no reminder (ADR 0417).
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
}

impl Release {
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

/// What persists between launches: the local day a reminder was last shown
/// and when the server was last asked (seconds since the Unix epoch).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub shown_day: Option<i64>,
    pub checked_at: Option<u64>,
}

impl Record {
    fn load(dir: &Path) -> Self {
        let Ok(bytes) = std::fs::read(dir.join(RECORD)) else {
            return Self::default();
        };
        let value: serde_json::Value = serde_json::from_slice(&bytes).unwrap_or_default();
        Self {
            shown_day: value["shown_day"].as_i64(),
            checked_at: value["checked_at"].as_u64(),
        }
    }
    fn save(&self, dir: &Path) -> std::io::Result<()> {
        use std::io::Write as _;
        std::fs::create_dir_all(dir)?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(
            serde_json::json!({"shown_day": self.shown_day, "checked_at": self.checked_at})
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

    /// Whether to ask the server now. Never twice in a day once shown,
    /// never more than once an hour otherwise.
    pub fn should_check(&self, now: u64, today: i64) -> bool {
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
            && self.record.shown_day != Some(today)
            && !recent
    }

    pub fn begin_check(&mut self, now: u64) {
        self.checking = true;
        self.record.checked_at = Some(now);
        self.persist();
    }

    /// The server's answer. Shows the reminder if the published package is
    /// newer and none was shown today; returns whether it did.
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
        if !newer || self.record.shown_day == Some(today) || self.shown.is_some() {
            return false;
        }
        // Counted when shown, so a dialog the app was killed under does not
        // come back the same day.
        self.record.shown_day = Some(today);
        self.persist();
        self.shown = Some(release);
        true
    }

    /// The person's choice; the page to open, if they chose to update.
    pub fn answer(&mut self, action: app::app_update_action::Action) -> Option<String> {
        let release = self.shown.take()?;
        match action {
            app::app_update_action::Action::Open => Some(release.page),
            app::app_update_action::Action::Later => None,
        }
    }

    pub fn prompt(&self) -> Option<app::AppUpdatePrompt> {
        let release = self.shown.as_ref()?;
        let version = match (release.build, release.version.is_empty()) {
            (Some(build), true) => t!(app_update::BUILD, build = build),
            (Some(build), false) => format!("{} ({build})", release.version),
            (None, _) => release.version.clone(),
        };
        Some(app::AppUpdatePrompt {
            title: t!(app_update::TITLE),
            message: t!(app_update::MESSAGE, version = version),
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
pub async fn fetch(platform: Platform) -> Result<Release, String> {
    match platform {
        Platform::Ios => {
            let data = get(OTA_HOST, OTA_PORT, IOS_VERSION_PATH, MAX_VERSION_FILE).await?;
            parse_release(&data)
        }
        Platform::Android | Platform::HarmonyOs => {
            newest_on_github(platform, |page, budget| {
                let path = format!("{RELEASES_PATH}?per_page={RELEASES_PER_PAGE}&page={page}");
                async move { get(GITHUB_API_HOST, 443, &path, budget).await }
            })
            .await
        }
    }
}

async fn get(host: &str, port: u16, path: &str, limit: usize) -> Result<Vec<u8>, String> {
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
        assert!(reminder.should_check(now, today));
        reminder.begin_check(now);
        // The installed version, or an older one: nothing to say.
        assert!(!reminder.checked(github_release("1.6.1"), today));
        assert!(!reminder.checked(github_release("1.5.9"), today));
        assert!(reminder.checked(github_release("1.6.2"), today));
        let prompt = reminder.prompt().unwrap();
        assert!(prompt.message.contains("1.6.2"));
        assert!(!prompt.message.contains('('), "no build number to show");
        assert_eq!(
            reminder.answer(Action::Open).as_deref(),
            Some("https://github.com/psyche08/Muster/releases/tag/v1.6.2")
        );
        // Without a product version there is nothing to compare with.
        let unknown = Reminder {
            own_version: None,
            ..android(dir.path())
        };
        assert!(!unknown.should_check(now + 2 * 86_400, today + 2));
    }

    #[test]
    fn reminds_of_a_newer_build_at_most_once_a_day() {
        let dir = tempfile::tempdir().unwrap();
        let now = 1_800_000_000;
        let today = local_day(now as i64);
        let mut reminder = phone(dir.path());
        assert!(reminder.should_check(now, today));
        reminder.begin_check(now);
        assert!(!reminder.should_check(now, today), "one check at a time");
        // The same build: nothing to say.
        assert!(!reminder.checked(release(189), today));
        assert!(reminder.prompt().is_none());
        // Within the hour a launch does not ask the server again.
        assert!(!reminder.should_check(now + 600, today));
        let later = now + CHECK_EVERY.as_secs();
        assert!(reminder.should_check(later, today));
        reminder.begin_check(later);
        assert!(reminder.checked(release(190), today));
        let prompt = reminder.prompt().unwrap();
        assert!(prompt.message.contains("1.6.2 (190)"));
        assert_eq!(reminder.answer(Action::Later), None);
        assert!(reminder.prompt().is_none());
        // Shown today: no more checks or reminders until tomorrow, even
        // after the app restarts.
        let mut restarted = phone(dir.path());
        let evening = later + 6 * 3600;
        assert!(!restarted.should_check(evening, today));
        assert!(!restarted.checked(release(191), today));
        assert!(restarted.should_check(evening, today + 1));
        restarted.begin_check(evening);
        assert!(restarted.checked(release(191), today + 1));
        assert_eq!(
            restarted.answer(Action::Open).as_deref(),
            Some("https://linsheng.dev:8443/muster/ios/")
        );
        // A choice without a dialog opens nothing.
        assert_eq!(restarted.answer(Action::Open), None);
    }

    #[test]
    fn testflight_desktops_and_unknown_builds_never_remind() {
        let dir = tempfile::tempdir().unwrap();
        let now = 1_800_000_000;
        let today = local_day(now as i64);
        let testflight = Reminder {
            source: Source::TestFlight,
            ..phone(dir.path())
        };
        assert!(!testflight.should_check(now, today));
        let desktop = Reminder {
            platform: None,
            ..phone(dir.path())
        };
        assert!(!desktop.should_check(now, today));
        let unknown = Reminder {
            own_build: None,
            ..phone(dir.path())
        };
        assert!(!unknown.should_check(now, today));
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
        assert!(reminder.should_check(now - 86_400, today));
        assert!(reminder.should_check(now + CHECK_EVERY.as_secs(), today));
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
