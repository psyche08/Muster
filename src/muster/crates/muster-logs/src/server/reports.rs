//! `POST /v1/reports` (ADR 0391): a problem report the owner chose to send.
//! It is verified like an upload (signature, digest, limits, clock), kept
//! under
//!
//! ```text
//! <root>/reports/<YYYY-MM-DD>/
//!     counts.json            reports each device sent that day
//!     <id>/report.json       the manifest without its key and digest, the
//!                            device, and the issue once filed
//!     <id>/<name>            each file as the device redacted it (0600)
//! ```
//!
//! and then filed in the owner's private GitHub repository
//! ([`super::github`]). A failure there answers 502 and keeps the stored
//! copy. Day directories go with the logs' retention.

use std::collections::{BTreeMap, HashSet};
use std::io::{self, Write};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::{Request, Response, StatusCode};
use muster_core::DeviceId;
use serde::Serialize;

use super::{Collector, IngestError, admit, clip, proxied_source, read_json, reply, secs, utc_day};
use crate::report::{self, Filed, Manifest};

/// The reports' directory under the root.
pub const DIR: &str = "reports";
/// The record's name in a report's directory; no file may take it.
const RECORD: &str = "report.json";
const COUNTS: &str = "counts.json";

/// A report verified and written to disk, not yet filed.
#[derive(Debug)]
pub struct Stored {
    /// Random hex: the directory's name and the collector's answer.
    pub id: String,
    /// The UTC day it arrived.
    pub day: String,
    pub dir: PathBuf,
    pub device: DeviceId,
    pub received_at: u64,
    pub manifest: Manifest,
    /// Each file's name and redacted text, in manifest order.
    pub files: Vec<(String, String)>,
}

#[derive(Serialize)]
struct Record<'a> {
    id: &'a str,
    device: String,
    network: Option<&'a str>,
    kind: String,
    version: String,
    commit: String,
    os: String,
    created_at: u64,
    received_at: u64,
    nonce: &'a str,
    title: &'a str,
    description: &'a str,
    files: &'a [report::File],
    issue_url: Option<&'a str>,
}

impl Collector {
    /// One report, from `source` when the collector sees the client
    /// directly. Blocking: verifies, decompresses and writes files.
    pub fn store_report(
        &self,
        body: &[u8],
        source: Option<IpAddr>,
        now: SystemTime,
    ) -> Result<Stored, IngestError> {
        let options = &self.options;
        if let (Some(ip), Some(per_hour)) = (source, options.source_reports_per_hour)
            && !admit(&mut self.report_sources.lock().unwrap(), ip, per_hour)
        {
            return Err(IngestError::RateLimited);
        }
        let opened = report::open(body)?;
        let now_secs = secs(now);
        if now_secs.abs_diff(opened.manifest.created_at) > options.max_skew.as_secs() {
            return Err(IngestError::Malformed(
                "clock too far from the collector's".into(),
            ));
        }
        check_names(&opened.files)?;
        if !admit(
            &mut self.report_devices.lock().unwrap(),
            opened.device,
            options.device_reports_per_hour,
        ) {
            return Err(IngestError::RateLimited);
        }
        let day = utc_day(now_secs);
        let day_dir = options.root.join(DIR).join(&day);
        let (id, dir) = {
            let _store = self.store.lock().unwrap();
            private_dir(&day_dir, true)?;
            let path = day_dir.join(COUNTS);
            let mut counts: BTreeMap<String, u32> = read_json(&path)?.unwrap_or_default();
            let device = opened.device.to_hex();
            if counts.get(&device).copied().unwrap_or(0) >= options.device_reports_per_day {
                return Err(IngestError::Quota);
            }
            if !admit(
                &mut self.reports.lock().unwrap(),
                (),
                options.reports_per_hour,
            ) {
                return Err(IngestError::RateLimited);
            }
            *counts.entry(device).or_default() += 1;
            replace_private(
                &path,
                &serde_json::to_vec_pretty(&counts).map_err(io::Error::other)?,
            )?;
            new_report_dir(&day_dir)?
        };
        // The directory is this report's alone, and today is never swept.
        for (name, text) in &opened.files {
            write_private(&dir.join(name), text.as_bytes())?;
        }
        let stored = Stored {
            id,
            day,
            dir,
            device: opened.device,
            received_at: now_secs,
            manifest: opened.manifest,
            files: opened.files,
        };
        write_record(&stored, None)?;
        Ok(stored)
    }
}

/// Each name once (in any case, for case-insensitive disks), and never the
/// record's.
fn check_names(files: &[(String, String)]) -> Result<(), IngestError> {
    let mut seen = HashSet::new();
    for (name, _) in files {
        let lower = name.to_ascii_lowercase();
        if lower == RECORD {
            return Err(IngestError::Malformed(format!(
                "file name {name:?} is reserved"
            )));
        }
        if !seen.insert(lower) {
            return Err(IngestError::Malformed(format!(
                "file {name:?} appears twice"
            )));
        }
    }
    Ok(())
}

/// Writes (or rewrites, once filed) the report's `report.json`.
pub fn write_record(stored: &Stored, issue_url: Option<&str>) -> io::Result<()> {
    let m = &stored.manifest;
    let record = Record {
        id: &stored.id,
        device: stored.device.to_hex(),
        network: m.network.as_deref(),
        kind: clip(&m.kind),
        version: clip(&m.version),
        commit: clip(&m.commit),
        os: clip(&m.os),
        created_at: m.created_at,
        received_at: stored.received_at,
        nonce: &m.nonce,
        title: &m.title,
        description: &m.description,
        files: &m.files,
        issue_url,
    };
    let json = serde_json::to_vec_pretty(&record).map_err(io::Error::other)?;
    replace_private(&stored.dir.join(RECORD), &json)
}

fn new_report_dir(day_dir: &Path) -> io::Result<(String, PathBuf)> {
    for _ in 0..4 {
        let id = hex::encode(rand::random::<[u8; 8]>());
        let dir = day_dir.join(&id);
        match private_dir(&dir, false) {
            Ok(()) => return Ok((id, dir)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::other("no free report id"))
}

fn private_dir(path: &Path, recursive: bool) -> io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(recursive);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(path)
}

/// A new file readable by the collector alone.
pub(super) fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_data()
}

/// Replaces `path` whole. The temporary name starts with a dot, which no
/// report file name does.
fn replace_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let temp = path.with_file_name(format!(".{name}.tmp"));
    match std::fs::remove_file(&temp) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    write_private(&temp, bytes)?;
    std::fs::rename(&temp, path)
}

/// Reads, stores and files one report.
pub(super) async fn handle(
    request: Request<Incoming>,
    collector: Arc<Collector>,
    source: Option<IpAddr>,
) -> Response<Full<Bytes>> {
    let Some(github) = collector.publisher() else {
        return reply(
            StatusCode::SERVICE_UNAVAILABLE,
            "reports are not configured\n",
        );
    };
    let source = source.or_else(|| proxied_source(&request));
    let declared = request
        .headers()
        .get(hyper::header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse::<usize>().ok());
    if declared.is_some_and(|len| len > report::MAX_BODY) {
        return reply(StatusCode::PAYLOAD_TOO_LARGE, "too large\n");
    }
    let body = match Limited::new(request.into_body(), report::MAX_BODY)
        .collect()
        .await
    {
        Ok(collected) => collected.to_bytes(),
        Err(_) => return reply(StatusCode::PAYLOAD_TOO_LARGE, "too large\n"),
    };
    let outcome = tokio::task::spawn_blocking(move || {
        collector.store_report(&body, source, SystemTime::now())
    })
    .await;
    let stored = match outcome {
        Ok(Ok(stored)) => stored,
        Ok(Err(error)) => {
            if matches!(error, IngestError::Io(_)) {
                log::warn!("report: {error}");
            } else {
                log::info!("refused report: {error}");
            }
            return reply(error.status(), format!("{error}\n"));
        }
        Err(error) => {
            log::warn!("report task: {error}");
            return reply(StatusCode::INTERNAL_SERVER_ERROR, "internal error\n");
        }
    };
    log::info!(
        "report {} stored: device {}, {} files",
        stored.id,
        stored.device.short(),
        stored.files.len()
    );
    match github.publish(&stored).await {
        Ok(issue_url) => {
            log::info!("report {} filed: {issue_url}", stored.id);
            let filed = Filed {
                id: stored.id.clone(),
                issue_url,
            };
            let url = filed.issue_url.clone();
            match tokio::task::spawn_blocking(move || write_record(&stored, Some(&url))).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => log::warn!("report {}: record: {error}", filed.id),
                Err(error) => log::warn!("report {}: record task: {error}", filed.id),
            }
            reply(
                StatusCode::OK,
                serde_json::to_vec(&filed).unwrap_or_default(),
            )
        }
        Err(reason) => {
            log::warn!("report {} kept but not filed: {reason}", stored.id);
            reply(StatusCode::BAD_GATEWAY, format!("{reason}\n"))
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use tokio::net::TcpListener;

    use super::super::fake_github::{
        APP_TOKEN, CODE, Fake, INSTALLATION, ISSUE_URL, REPO, TOKEN, fake_github,
    };
    use super::super::github::{GitHub, base64};
    use super::super::github_app::CREDENTIALS;
    use super::super::setup::{self, Setup};
    use super::super::{Options, serve};
    use super::*;
    use crate::report::Draft;
    use crate::upload::Identity;

    fn options(root: &Path, api: Option<&str>) -> Options {
        let mut options = Options::new(root.into());
        options.github = api.map(|api| Arc::new(GitHub::new(api, REPO, TOKEN).unwrap()));
        options
    }

    /// A plain collector on loopback: its base URL.
    async fn serve_at(options: Options) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(serve(listener, None, Arc::new(Collector::new(options))));
        format!("http://{addr}")
    }

    /// A plain collector on loopback: its report URL.
    async fn collector(options: Options) -> String {
        format!("{}{}", serve_at(options).await, report::PATH)
    }

    /// Options with GitHub App setup and no publisher yet.
    fn app_options(root: &Path, api: &str) -> Options {
        let mut options = Options::new(root.into());
        options.setup = Some(Arc::new(
            Setup::new(api, "https://github.example.com", REPO).unwrap(),
        ));
        options
    }

    /// A browser over the tunnel: no redirects followed.
    fn browser() -> reqwest::Client {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap()
    }

    /// The `state` in the setup page's first form.
    fn state(page: &str) -> String {
        let at = page.find("state=").expect("a state in the page") + "state=".len();
        page[at..]
            .chars()
            .take_while(char::is_ascii_hexdigit)
            .collect()
    }

    fn identity() -> Identity {
        Identity {
            signer: Arc::new(muster_core::identity::SoftSigner::generate()),
            network: Some([7; 32]),
            kind: "desktop".into(),
            version: "1.0.0".into(),
            commit: "0000000".into(),
            names: vec![],
        }
    }

    fn draft() -> Draft {
        Draft {
            title: "Send stalls for @fixture-owner".into(),
            description: "Open the fixture session and send.\n```\n@fixture-team".into(),
            files: vec![
                ("musterd.log".into(), "INFO fixture daemon line\n".into()),
                ("session-1.md".into(), "# Fixture session\n\nhello\n".into()),
            ],
        }
    }

    fn seal(draft: &Draft, identity: &Identity) -> Vec<u8> {
        report::seal(draft, identity, report::now_secs()).unwrap()
    }

    /// The only day directory under the reports.
    fn day(root: &Path) -> String {
        let days = super::super::read_dirs(&root.join(DIR)).unwrap();
        assert_eq!(days.len(), 1, "{days:?}");
        days[0].file_name().unwrap().to_str().unwrap().to_owned()
    }

    fn record(root: &Path, id: &str) -> Value {
        let path = root.join(DIR).join(day(root)).join(id).join(RECORD);
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
    }

    #[tokio::test]
    async fn a_report_is_stored_committed_and_filed_as_an_issue() {
        let root = tempfile::tempdir().unwrap();
        let (api, seen) = fake_github(Fake::default()).await;
        let url = collector(options(root.path(), Some(&api))).await;
        let identity = identity();

        let filed = report::submit(&url, seal(&draft(), &identity))
            .await
            .unwrap();
        assert_eq!(filed.issue_url, ISSUE_URL);
        assert!(filed.id.len() == 16 && filed.id.bytes().all(|b| b.is_ascii_hexdigit()));

        let day = day(root.path());
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 3, "{seen:#?}");
        for (request, (name, text)) in seen.iter().zip(&draft().files) {
            assert_eq!(request.method, "PUT");
            assert_eq!(
                request.path,
                format!("/repos/{REPO}/contents/reports/{day}/{}/{name}", filed.id)
            );
            assert_eq!(
                request.body["message"],
                format!("Report {}: {name}", filed.id)
            );
            assert_eq!(request.body["content"], base64(text.as_bytes()));
        }
        for request in seen.iter() {
            let header = |name: &str| request.headers.get(name).unwrap().to_str().unwrap();
            assert_eq!(header("authorization"), format!("Bearer {TOKEN}"));
            assert_eq!(header("accept"), "application/vnd.github+json");
            assert_eq!(header("x-github-api-version"), "2022-11-28");
            assert!(header("user-agent").starts_with("muster-logs/"));
        }
        let issue = &seen[2];
        assert_eq!(
            (issue.method.as_str(), issue.path.as_str()),
            ("POST", &*format!("/repos/{REPO}/issues"))
        );
        assert_eq!(
            issue.body["title"],
            "Send stalls for @\u{200D}fixture-owner"
        );
        assert_eq!(issue.body["labels"], json!(["report"]));
        let body = issue.body["body"].as_str().unwrap();
        assert!(
            body.contains(
                "> ````text\n> Open the fixture session and send.\n> ```\n> @fixture-team\n> ````\n"
            ),
            "{body}"
        );
        assert!(body.contains(&format!(
            "- [`musterd.log`](https://github.example.com/{REPO}/blob/main/reports/{day}/{}/musterd.log) (25 B)",
            filed.id
        )), "{body}");
        assert!(
            !body.contains("fixture daemon line") && !body.contains("hello"),
            "{body}"
        );

        let dir = root.path().join(DIR).join(&day).join(&filed.id);
        for (name, text) in &draft().files {
            assert_eq!(&std::fs::read_to_string(dir.join(name)).unwrap(), text);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(dir.join(name))
                    .unwrap()
                    .permissions()
                    .mode();
                assert_eq!(mode & 0o777, 0o600, "{name}");
            }
        }
        let record = record(root.path(), &filed.id);
        assert_eq!(
            record["device"],
            identity.signer.public_key().device_id().to_hex()
        );
        assert_eq!(record["issue_url"], ISSUE_URL);
        assert_eq!(record["title"], "Send stalls for @fixture-owner");
        assert!(record.get("key").is_none() && record.get("payload_sha256").is_none());
    }

    #[tokio::test]
    async fn a_missing_label_is_retried_once_without_labels() {
        let root = tempfile::tempdir().unwrap();
        let (api, seen) = fake_github(Fake {
            refuse_labels: true,
            ..Fake::default()
        })
        .await;
        let url = collector(options(root.path(), Some(&api))).await;
        let filed = report::submit(&url, seal(&draft(), &identity()))
            .await
            .unwrap();
        assert_eq!(filed.issue_url, ISSUE_URL);
        let seen = seen.lock().unwrap();
        let issues: Vec<_> = seen
            .iter()
            .filter(|r| r.path.ends_with("/issues"))
            .collect();
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].body["labels"], json!(["report"]));
        assert!(issues[1].body.get("labels").is_none());
        assert_eq!(issues[1].body["title"], issues[0].body["title"]);
    }

    #[tokio::test]
    async fn a_github_failure_answers_502_and_keeps_the_report() {
        let root = tempfile::tempdir().unwrap();
        let (api, _) = fake_github(Fake {
            fail_issues: true,
            ..Fake::default()
        })
        .await;
        let url = collector(options(root.path(), Some(&api))).await;
        let error = report::submit(&url, seal(&draft(), &identity()))
            .await
            .unwrap_err();
        assert!(
            error.contains("502") && error.contains("GitHub issue: 500"),
            "{error}"
        );
        let day = root.path().join(DIR).join(day(root.path()));
        let ids: Vec<_> = super::super::read_dirs(&day).unwrap();
        assert_eq!(ids.len(), 1);
        assert!(ids[0].join("musterd.log").is_file());
        let id = ids[0].file_name().unwrap().to_str().unwrap();
        assert_eq!(record(root.path(), id)["issue_url"], Value::Null);
    }

    #[tokio::test]
    async fn without_github_reports_answer_503() {
        let root = tempfile::tempdir().unwrap();
        let url = collector(options(root.path(), None)).await;
        let error = report::submit(&url, seal(&draft(), &identity()))
            .await
            .unwrap_err();
        assert!(
            error.contains("503") && error.contains("reports are not configured"),
            "{error}"
        );
        assert!(!root.path().join(DIR).exists());
    }

    #[tokio::test]
    async fn tampered_or_foreign_reports_are_refused_and_nothing_is_filed() {
        let root = tempfile::tempdir().unwrap();
        let (api, seen) = fake_github(Fake::default()).await;
        let url = collector(options(root.path(), Some(&api))).await;
        let body = seal(&draft(), &identity());

        let mut payload = body.clone();
        *payload.last_mut().unwrap() ^= 1;
        let error = report::submit(&url, payload).await.unwrap_err();
        assert!(error.contains("400"), "{error}");

        let manifest_len = u32::from_be_bytes(body[5..9].try_into().unwrap()) as usize;
        let mut signature = body.clone();
        signature[9 + manifest_len + 2 + 20] ^= 1;
        let error = report::submit(&url, signature).await.unwrap_err();
        assert!(error.contains("403"), "{error}");

        let mut upload = body.clone();
        upload[..4].copy_from_slice(crate::wire::MAGIC);
        let error = report::submit(&url, upload).await.unwrap_err();
        assert!(error.contains("400"), "{error}");

        assert!(seen.lock().unwrap().is_empty());
        assert!(!root.path().join(DIR).exists());
    }

    #[tokio::test]
    async fn a_device_past_its_hourly_limit_gets_429() {
        let root = tempfile::tempdir().unwrap();
        let (api, _) = fake_github(Fake::default()).await;
        let mut options = options(root.path(), Some(&api));
        options.device_reports_per_hour = 1;
        let url = collector(options).await;
        let first = identity();
        report::submit(&url, seal(&draft(), &first)).await.unwrap();
        let error = report::submit(&url, seal(&draft(), &first))
            .await
            .unwrap_err();
        assert!(error.contains("429"), "{error}");
        report::submit(&url, seal(&draft(), &identity()))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn a_github_app_set_up_over_the_tunnel_files_reports_with_installation_tokens() {
        let root = tempfile::tempdir().unwrap();
        let (api, seen) = fake_github(Fake::default()).await;
        let base = serve_at(app_options(root.path(), &api)).await;
        let browser = browser();
        let get = |path: String| browser.get(format!("{base}{path}")).send();

        let before = report::submit(
            &format!("{base}{}", report::PATH),
            seal(&draft(), &identity()),
        )
        .await
        .unwrap_err();
        assert!(before.contains("503"), "{before}");

        let page = get(setup::PAGE.into()).await.unwrap();
        assert_eq!(page.status(), 200);
        let csp = page.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .to_owned();
        assert!(csp.contains("default-src 'none'"), "{csp}");
        let page = page.text().await.unwrap();
        let state = state(&page);
        assert_eq!(state.len(), 32, "{page}");
        assert!(page.contains(&format!(
            "action=\"https://github.example.com/settings/apps/new?state={state}\""
        )));
        let port = base.rsplit(':').next().unwrap();
        assert!(
            page.contains(&format!(
                "&quot;redirect_url&quot;:&quot;http://127.0.0.1:{port}/setup/github/callback&quot;"
            )),
            "{page}"
        );

        let forged = get(format!(
            "{}?code={CODE}&state={}",
            setup::CALLBACK,
            "0".repeat(32)
        ))
        .await
        .unwrap();
        assert_eq!(forged.status(), 403);
        assert!(!root.path().join(CREDENTIALS).exists());

        let created = get(format!("{}?code={CODE}&state={state}", setup::CALLBACK))
            .await
            .unwrap();
        assert_eq!(created.status(), 303);
        assert_eq!(
            created.headers()["location"],
            "https://github.example.com/apps/muster-reports-fixture/installations/new"
        );
        assert!(root.path().join(CREDENTIALS).is_file());
        let replayed = get(format!("{}?code={CODE}&state={state}", setup::CALLBACK))
            .await
            .unwrap();
        assert_eq!(replayed.status(), 403);

        let installed = get(setup::INSTALLED.into()).await.unwrap();
        assert_eq!(installed.status(), 200);
        assert!(
            installed
                .text()
                .await
                .unwrap()
                .contains("muster-reports-fixture[bot]")
        );
        let again = get(setup::PAGE.into()).await.unwrap().text().await.unwrap();
        assert!(!again.contains("<form"), "{again}");

        let url = format!("{base}{}", report::PATH);
        for _ in 0..2 {
            let filed = report::submit(&url, seal(&draft(), &identity()))
                .await
                .unwrap();
            assert_eq!(filed.issue_url, ISSUE_URL);
        }
        let seen = seen.lock().unwrap();
        let tokens: Vec<_> = seen
            .iter()
            .filter(|r| r.path == format!("/app/installations/{INSTALLATION}/access_tokens"))
            .collect();
        assert_eq!(tokens.len(), 1, "one token serves both reports");
        assert_eq!(tokens[0].body["repositories"], json!(["muster-reports"]));
        let filing: Vec<_> = seen
            .iter()
            .filter(|r| {
                r.path.starts_with(&format!("/repos/{REPO}/")) && !r.path.ends_with("/installation")
            })
            .collect();
        assert_eq!(filing.len(), 6, "{filing:#?}");
        for request in filing {
            assert_eq!(
                request.header("authorization"),
                format!("Bearer {APP_TOKEN}")
            );
        }
        assert!(
            seen.iter()
                .all(|r| !r.header("authorization").contains(TOKEN))
        );
    }

    #[tokio::test]
    async fn an_app_that_is_not_installed_is_shown_and_reports_answer_502() {
        let root = tempfile::tempdir().unwrap();
        let (api, _) = fake_github(Fake {
            not_installed: true,
            ..Fake::default()
        })
        .await;
        let base = serve_at(app_options(root.path(), &api)).await;
        let browser = browser();
        let page = browser
            .get(format!("{base}{}", setup::PAGE))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        let created = browser
            .get(format!(
                "{base}{}?code={CODE}&state={}",
                setup::CALLBACK,
                state(&page)
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(created.status(), 303);
        let installed = browser
            .get(format!("{base}{}", setup::INSTALLED))
            .send()
            .await
            .unwrap();
        assert_eq!(installed.status(), 409);
        let text = installed.text().await.unwrap();
        assert!(
            text.contains(
                "muster-reports-fixture is not installed on example-owner/muster-reports"
            ) && text.contains(
                "https://github.example.com/apps/muster-reports-fixture/installations/new"
            ),
            "{text}"
        );
        let error = report::submit(
            &format!("{base}{}", report::PATH),
            seal(&draft(), &identity()),
        )
        .await
        .unwrap_err();
        assert!(
            error.contains("502") && error.contains("not installed"),
            "{error}"
        );
    }

    #[tokio::test]
    async fn a_saved_app_is_never_replaced_by_a_second_setup() {
        let root = tempfile::tempdir().unwrap();
        let (api, _) = fake_github(Fake::default()).await;
        std::fs::write(root.path().join(CREDENTIALS), "{").unwrap();
        let base = serve_at(app_options(root.path(), &api)).await;
        let page = browser()
            .get(format!("{base}{}", setup::PAGE))
            .send()
            .await
            .unwrap();
        assert_eq!(page.status(), 409);
        let text = page.text().await.unwrap();
        assert!(
            text.contains("did not load") && !text.contains("<form"),
            "{text}"
        );
        assert_eq!(
            std::fs::read_to_string(root.path().join(CREDENTIALS)).unwrap(),
            "{"
        );
    }

    #[tokio::test]
    async fn setup_pages_refuse_requests_that_came_through_a_proxy() {
        let root = tempfile::tempdir().unwrap();
        let (api, _) = fake_github(Fake::default()).await;
        let base = serve_at(app_options(root.path(), &api)).await;
        let browser = browser();
        for (name, value) in [
            ("x-real-ip", "192.0.2.1"),
            ("cf-connecting-ip", "192.0.2.1"),
            ("host", "muster-logs-cdn.example.com"),
        ] {
            let answer = browser
                .get(format!("{base}{}", setup::PAGE))
                .header(name, value)
                .send()
                .await
                .unwrap();
            assert_eq!(answer.status(), 404, "{name}");
        }
    }

    #[test]
    fn daily_source_and_overall_limits_refuse() {
        let root = tempfile::tempdir().unwrap();
        let mut options = options(root.path(), None);
        options.device_reports_per_day = 1;
        options.source_reports_per_hour = Some(1);
        options.reports_per_hour = 2;
        let collector = Collector::new(options);
        let now = SystemTime::now();
        let one = identity();
        let address: IpAddr = "192.0.2.10".parse().unwrap();
        collector
            .store_report(&seal(&draft(), &one), Some(address), now)
            .unwrap();
        let again = collector.store_report(&seal(&draft(), &one), None, now);
        assert!(matches!(again, Err(IngestError::Quota)), "{again:?}");
        let from_address = collector.store_report(&seal(&draft(), &identity()), Some(address), now);
        assert!(
            matches!(from_address, Err(IngestError::RateLimited)),
            "{from_address:?}"
        );
        collector
            .store_report(&seal(&draft(), &identity()), None, now)
            .unwrap();
        let overall = collector.store_report(&seal(&draft(), &identity()), None, now);
        assert!(
            matches!(overall, Err(IngestError::RateLimited)),
            "{overall:?}"
        );
        let counts: BTreeMap<String, u32> = serde_json::from_slice(
            &std::fs::read(root.path().join(DIR).join(day(root.path())).join(COUNTS)).unwrap(),
        )
        .unwrap();
        assert_eq!(
            counts.get(&one.signer.public_key().device_id().to_hex()),
            Some(&1)
        );
    }

    #[test]
    fn duplicate_or_reserved_names_and_old_clocks_are_refused() {
        let root = tempfile::tempdir().unwrap();
        let collector = Collector::new(options(root.path(), None));
        let now = SystemTime::now();
        for files in [
            vec![("app.log", "a\n"), ("App.log", "b\n")],
            vec![("report.json", "{}\n")],
            vec![("Report.JSON", "{}\n")],
        ] {
            let draft = Draft {
                files: files
                    .iter()
                    .map(|(n, t)| (n.to_string(), t.to_string()))
                    .collect(),
                ..draft()
            };
            let refused = collector.store_report(&seal(&draft, &identity()), None, now);
            assert!(
                matches!(refused, Err(IngestError::Malformed(_))),
                "{refused:?}"
            );
        }
        let stale = report::seal(&draft(), &identity(), report::now_secs() - 3 * 86_400).unwrap();
        let refused = collector.store_report(&stale, None, now);
        assert!(
            matches!(refused, Err(IngestError::Malformed(_))),
            "{refused:?}"
        );
        assert!(!root.path().join(DIR).exists());
    }

    #[test]
    fn report_days_past_the_retention_are_swept() {
        let root = tempfile::tempdir().unwrap();
        let collector = Collector::new(options(root.path(), None));
        let now = SystemTime::now();
        let stored = collector
            .store_report(&seal(&draft(), &identity()), None, now)
            .unwrap();
        let old = root
            .path()
            .join(DIR)
            .join("2000-01-01")
            .join("0123456789abcdef");
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("musterd.log"), "old\n").unwrap();
        assert_eq!(collector.sweep(now).unwrap(), 1);
        assert!(!root.path().join(DIR).join("2000-01-01").exists());
        assert!(stored.dir.join("musterd.log").is_file());
    }
}
