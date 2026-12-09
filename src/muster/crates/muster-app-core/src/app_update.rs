//! The phone update reminder (ADR 0417). A phone cannot replace its own app,
//! so Shared Rust only decides whether to remind: it reads the build number
//! published next to the platform's download page, compares it with this
//! app's build, and shows a dialog at most once per local calendar day. The
//! shell renders the dialog; "Update" opens the fixed download page.
//!
//! The version file is unsigned: the worst a forged one can do is show the
//! reminder, which only ever opens the page compiled in here.
use muster_i18n::t;
use muster_proto::app;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

const HOST: &str = "linsheng.dev";
const PORT: u16 = 8443;
/// Same host and release root as the desktop feed.
const BASE: &str = "https://linsheng.dev:8443/muster/";
/// Launches and returns to the foreground within this time reuse the last
/// answer instead of asking the server again.
pub(crate) const CHECK_EVERY: Duration = Duration::from_secs(3600);
const MAX_VERSION_FILE: usize = 4096;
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
    fn dir(self) -> &'static str {
        match self {
            Self::Ios => "ios",
            Self::Android => "android",
            Self::HarmonyOs => "harmonyos",
        }
    }
    fn version_path(self) -> String {
        format!("/muster/{}/version.json", self.dir())
    }
    /// The download page the reminder opens: the registered-device OTA page
    /// on iOS, the APK or HAP page on Android and HarmonyOS.
    pub fn page_url(self) -> String {
        format!("{BASE}{}/", self.dir())
    }
}

/// Where this installation came from, as the shell observed it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    /// The download page (OTA, APK, HAP) or a development build.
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

/// What the download page publishes: `{"build": 190, "version": "1.6.2"}`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    pub build: u64,
    pub version: String,
}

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
    Ok(Release { build, version })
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
        self.platform.is_some()
            && self.source != Source::TestFlight
            && self.own_build.is_some()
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

    /// The server's answer. Shows the reminder if the published build is
    /// newer and none was shown today; returns whether it did.
    pub fn checked(&mut self, result: Result<Release, String>, today: i64) -> bool {
        self.checking = false;
        let release = match result {
            Ok(release) => release,
            Err(e) => {
                log::info!("update reminder: no answer from the download page: {e}");
                return false;
            }
        };
        let newer = self.own_build.is_some_and(|own| release.build > own);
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
        self.shown.take()?;
        match action {
            app::app_update_action::Action::Open => self.platform.map(Platform::page_url),
            app::app_update_action::Action::Later => None,
        }
    }

    pub fn prompt(&self) -> Option<app::AppUpdatePrompt> {
        let release = self.shown.as_ref()?;
        let version = if release.version.is_empty() {
            t!(app_update::BUILD, build = release.build)
        } else {
            format!("{} ({})", release.version, release.build)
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

/// Reads the platform's published build over DoH and verified HTTPS, like
/// the desktop feed: no system DNS, proxy or redirect.
pub async fn fetch(platform: Platform) -> Result<Release, String> {
    let addresses = muster_net::doh::resolve(HOST, PORT)
        .await
        .map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .https_only(true)
        .dns_resolver(std::sync::Arc::new(NoSystemDns))
        .resolve_to_addrs(HOST, &addresses)
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let mut response = client
        .get(format!("https://{HOST}:{PORT}{}", platform.version_path()))
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(format!("download page returned {}", response.status()));
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if data.len() + chunk.len() > MAX_VERSION_FILE {
            return Err("version file too large".into());
        }
        data.extend_from_slice(&chunk);
    }
    parse_release(&data)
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
            build,
            version: "1.6.2".into(),
        })
    }

    #[test]
    fn reads_the_build_from_the_shell_version() {
        assert_eq!(own_build("1.6.1 (189)"), Some(189));
        assert_eq!(own_build(" 1.6.1 (50) "), Some(50));
        assert_eq!(own_build("1.6.1"), None);
        assert_eq!(own_build("1.6.1 (dev)"), None);
        assert_eq!(own_build("1.6.1 (0)"), None);
    }

    #[test]
    fn parses_the_published_version_file() {
        assert_eq!(
            parse_release(br#"{"build":190,"version":"1.6.2"}"#),
            Ok(Release {
                build: 190,
                version: "1.6.2".into()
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
    fn download_pages_are_fixed_per_platform() {
        assert_eq!(
            Platform::Android.page_url(),
            "https://linsheng.dev:8443/muster/android/"
        );
        assert_eq!(
            Platform::HarmonyOs.version_path(),
            "/muster/harmonyos/version.json"
        );
    }
}
