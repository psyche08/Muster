//! Files a stored problem report in the owner's private GitHub repository
//! (ADR 0391). Each file is committed with the contents API under
//! `reports/<YYYY-MM-DD>/<id>/<name>`, then one issue labelled `report`
//! links them. The collector authenticates as a GitHub App whose key only
//! it holds (ADR 0395, [`super::github_app`]), or with a token from its
//! environment.
//!
//! Everything in a report is the sender's. The title cannot mention anyone,
//! the description is shown fenced inside a quote, the facts are reduced to
//! plain characters, and no file's text goes into the issue.

use std::fmt;
use std::time::{Duration, Instant};

use reqwest::StatusCode;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderMap, HeaderName, HeaderValue};
use serde::Deserialize;
use serde_json::json;

use super::github_app::{App, TOKEN_REUSE};
use super::reports::Stored;
use super::{UNJOINED, secs, utc_day};
use crate::report::Manifest;

/// Where the GitHub REST API answers.
pub const DEFAULT_API: &str = "https://api.github.com";
/// The label each report's issue gets, when the repository lets it.
pub const LABEL: &str = "report";
const API_VERSION: &str = "2022-11-28";
/// One request to GitHub at most.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
/// One report at most: the wait for the report before it, every file and
/// the issue. Cloudflare drops an origin that has not answered in 100 s
/// (ADR 0394); nginx waits 95 s and the device 120 s.
pub const PUBLISH_TIMEOUT: Duration = Duration::from_secs(90);
/// Characters of a fact shown in the issue at most.
const MAX_FACT: usize = 64;

/// How the publisher proves itself to GitHub.
enum Auth {
    /// A token from the environment (`MUSTER_LOGS_GITHUB_TOKEN`).
    Token(HeaderValue),
    /// A GitHub App: installation tokens minted as they are needed.
    App(Box<App>),
}

/// The publisher: an API base URL, a repository, a client and its
/// credentials. Its `Debug` never shows a token or key.
pub struct GitHub {
    api: String,
    repo: String,
    client: reqwest::Client,
    auth: Auth,
    /// One report at a time: concurrent commits to one branch conflict.
    turn: tokio::sync::Mutex<()>,
}

impl fmt::Debug for GitHub {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitHub")
            .field("api", &self.api)
            .field("repo", &self.repo)
            .field("app", &self.app().map(App::slug))
            .finish_non_exhaustive()
    }
}

/// Why a request failed: GitHub's status when it answered, and a short
/// reason safe to show the device.
type Failure = (Option<StatusCode>, String);

#[derive(Default, Deserialize)]
struct Created {
    content: Option<Content>,
}

#[derive(Deserialize)]
struct Content {
    html_url: Option<String>,
}

#[derive(Deserialize)]
struct Issue {
    html_url: String,
}

#[derive(Deserialize)]
struct Installation {
    id: u64,
}

#[derive(Deserialize)]
struct AccessToken {
    token: String,
}

/// A client for GitHub's REST API, with no credentials of its own.
pub(super) fn client() -> Result<reqwest::Client, String> {
    let mut headers = HeaderMap::new();
    headers.insert(
        ACCEPT,
        HeaderValue::from_static("application/vnd.github+json"),
    );
    headers.insert(
        HeaderName::from_static("x-github-api-version"),
        HeaderValue::from_static(API_VERSION),
    );
    reqwest::Client::builder()
        .default_headers(headers)
        .user_agent(concat!("muster-logs/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(REQUEST_TIMEOUT)
        // A redirect could carry a token elsewhere; a moved repository is a
        // configuration error, not something to follow.
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|e| format!("GitHub client: {e}"))
}

/// `Bearer <secret>`, marked sensitive so no log or debug output shows it.
fn bearer(secret: &str) -> Option<HeaderValue> {
    let mut value = HeaderValue::from_str(&format!("Bearer {secret}")).ok()?;
    value.set_sensitive(true);
    Some(value)
}

impl GitHub {
    /// Files with a token. `api` is https (http to loopback for tests);
    /// `repo` is `owner/name`.
    pub fn new(api: &str, repo: &str, token: &str) -> Result<Self, String> {
        let token = token.trim();
        let auth = bearer(token)
            .filter(|_| !token.is_empty())
            .ok_or("GitHub token: empty or not a header value")?;
        Self::build(api, repo, Auth::Token(auth))
    }

    /// Files as a GitHub App installed on `repo`.
    pub fn with_app(api: &str, repo: &str, app: App) -> Result<Self, String> {
        Self::build(api, repo, Auth::App(Box::new(app)))
    }

    fn build(api: &str, repo: &str, auth: Auth) -> Result<Self, String> {
        let api = check_api(api)?;
        let repo = repo.trim();
        if !valid_repo(repo) {
            return Err(format!("GitHub repository {repo:?}: expected owner/name"));
        }
        Ok(Self {
            api,
            repo: repo.to_owned(),
            client: client()?,
            auth,
            turn: tokio::sync::Mutex::new(()),
        })
    }

    pub fn api(&self) -> &str {
        &self.api
    }

    pub fn repo(&self) -> &str {
        &self.repo
    }

    /// The App this publisher files as, if it is one.
    pub fn app(&self) -> Option<&App> {
        match &self.auth {
            Auth::App(app) => Some(app),
            Auth::Token(_) => None,
        }
    }

    /// The App's installation on the repository: its id, or why there is
    /// none. A token publisher has none.
    pub async fn installation(&self) -> Result<u64, String> {
        let app = self.app().ok_or("not a GitHub App")?;
        let jwt = self.jwt(app).map_err(|(_, reason)| reason)?;
        self.installation_id(app, &jwt)
            .await
            .map_err(|(_, reason)| reason)
    }

    /// The credential for one request: the token, or the App's
    /// installation token, minted again when it is 50 minutes old.
    async fn authorization(&self) -> Result<HeaderValue, Failure> {
        let app = match &self.auth {
            Auth::Token(token) => return Ok(token.clone()),
            Auth::App(app) => app,
        };
        let mut held = app.token.lock().await;
        if let Some((token, minted)) = held.as_ref()
            && minted.elapsed() < TOKEN_REUSE
        {
            return Ok(token.clone());
        }
        let jwt = self.jwt(app)?;
        let installation = self.installation_id(app, &jwt).await?;
        let name = self.repo.split_once('/').map_or("", |(_, name)| name);
        // The token covers this repository only, whatever else the App is
        // installed on.
        let answer = self
            .call(
                self.client.post(format!(
                    "{}/app/installations/{installation}/access_tokens",
                    self.api
                )),
                &jwt,
                Some(&json!({ "repositories": [name] })),
                "installation token",
            )
            .await?;
        let token = serde_json::from_slice::<AccessToken>(&answer)
            .ok()
            .and_then(|t| bearer(&t.token).filter(|_| !t.token.is_empty()))
            .ok_or((
                None,
                "GitHub installation token: no token in the answer".into(),
            ))?;
        *held = Some((token.clone(), Instant::now()));
        Ok(token)
    }

    fn jwt(&self, app: &App) -> Result<HeaderValue, Failure> {
        let now = secs(std::time::SystemTime::now());
        app.jwt(now)
            .ok()
            .and_then(|jwt| bearer(&jwt))
            .ok_or((None, "GitHub App key: signing failed".into()))
    }

    async fn installation_id(&self, app: &App, jwt: &HeaderValue) -> Result<u64, Failure> {
        let url = format!("{}/repos/{}/installation", self.api, self.repo);
        let answer = match self
            .call(self.client.get(url), jwt, None, "installation")
            .await
        {
            Err((Some(StatusCode::NOT_FOUND), _)) => {
                return Err((
                    Some(StatusCode::NOT_FOUND),
                    format!(
                        "GitHub App {} is not installed on {}",
                        app.slug(),
                        self.repo
                    ),
                ));
            }
            other => other?,
        };
        serde_json::from_slice::<Installation>(&answer)
            .map(|i| i.id)
            .map_err(|_| (None, "GitHub installation: no id in the answer".into()))
    }

    /// Commits the report's files, then opens its issue. Returns the
    /// issue's URL, or a short reason.
    pub async fn publish(&self, report: &Stored) -> Result<String, String> {
        tokio::time::timeout(PUBLISH_TIMEOUT, async {
            let _turn = self.turn.lock().await;
            self.publish_now(report).await
        })
        .await
        .unwrap_or_else(|_| Err("GitHub: timed out".into()))
    }

    async fn publish_now(&self, report: &Stored) -> Result<String, String> {
        let mut links = Vec::with_capacity(report.files.len());
        for (name, text) in &report.files {
            let url = format!(
                "{}/repos/{}/contents/{}",
                self.api,
                self.repo,
                content_path(&report.day, &report.id, name)
            );
            let body = json!({
                "message": format!("Report {}: {name}", report.id),
                "content": base64(text.as_bytes()),
            });
            let answer = self
                .send(self.client.put(url), &body, &format!("contents {name}"))
                .await
                .map_err(|(_, reason)| reason)?;
            let created: Created = serde_json::from_slice(&answer).unwrap_or_default();
            links.push(
                created
                    .content
                    .and_then(|c| c.html_url)
                    .filter(|url| safe_url(url)),
            );
        }
        let title = issue_title(&report.manifest);
        let body = issue_body(report, &links);
        let url = format!("{}/repos/{}/issues", self.api, self.repo);
        let labelled = json!({ "title": title, "body": body, "labels": [LABEL] });
        let answer = match self.send(self.client.post(&url), &labelled, "issue").await {
            // A label the repository lacks (or the token may not create).
            Err((Some(StatusCode::UNPROCESSABLE_ENTITY), _)) => {
                log::info!(
                    "GitHub refused the {LABEL:?} label; filing report {} without labels",
                    report.id
                );
                let plain = json!({ "title": title, "body": body });
                self.send(self.client.post(&url), &plain, "issue").await
            }
            other => other,
        }
        .map_err(|(_, reason)| reason)?;
        serde_json::from_slice::<Issue>(&answer)
            .ok()
            .map(|issue| issue.html_url)
            .filter(|url| safe_url(url))
            .ok_or_else(|| "GitHub issue: no URL in the answer".into())
    }

    async fn send(
        &self,
        request: reqwest::RequestBuilder,
        body: &serde_json::Value,
        step: &str,
    ) -> Result<Vec<u8>, Failure> {
        let auth = self.authorization().await?;
        let result = self.call(request, &auth, Some(body), step).await;
        // A token GitHub no longer takes (the App was reinstalled, say) is
        // minted again for the next report.
        if let (Err((Some(StatusCode::UNAUTHORIZED), _)), Auth::App(app)) = (&result, &self.auth) {
            *app.token.lock().await = None;
        }
        result
    }

    async fn call(
        &self,
        request: reqwest::RequestBuilder,
        auth: &HeaderValue,
        body: Option<&serde_json::Value>,
        step: &str,
    ) -> Result<Vec<u8>, Failure> {
        let request = request.header(AUTHORIZATION, auth.clone());
        let request = match body {
            Some(body) => request
                .header(CONTENT_TYPE, "application/json")
                .body(body.to_string()),
            None => request,
        };
        let response = request.send().await.map_err(|error| {
            log::warn!("GitHub {step}: {error}");
            let why = if error.is_timeout() {
                "timed out"
            } else {
                "request failed"
            };
            (None, format!("GitHub {step}: {why}"))
        })?;
        let status = response.status();
        let bytes = response.bytes().await.map_err(|error| {
            log::warn!("GitHub {step}: {status}: {error}");
            (Some(status), format!("GitHub {step}: {status}"))
        })?;
        if status.is_success() {
            Ok(bytes.to_vec())
        } else {
            log::warn!("GitHub {step}: {status}: {}", message(&bytes));
            Err((Some(status), format!("GitHub {step}: {status}")))
        }
    }
}

/// An API base URL without its trailing slash: https, or http to loopback
/// for tests.
pub(super) fn check_api(api: &str) -> Result<String, String> {
    let api = api.trim().trim_end_matches('/');
    crate::upload::check_url(api)
        .map_err(|_| format!("GitHub API {api:?}: https only (http to loopback for tests)"))?;
    Ok(api.to_owned())
}

/// GitHub's own explanation of a refusal, bounded and printable, for the log.
pub(super) fn message(bytes: &[u8]) -> String {
    let text = serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .and_then(|v| v.get("message")?.as_str().map(str::to_owned))
        .unwrap_or_else(|| String::from_utf8_lossy(bytes).into_owned());
    text.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// Where a report's file goes in the repository.
pub fn content_path(day: &str, id: &str, name: &str) -> String {
    format!("reports/{day}/{id}/{name}")
}

/// `owner/name` in the characters GitHub allows.
pub fn valid_repo(repo: &str) -> bool {
    let mut parts = repo.split('/');
    let (Some(owner), Some(name), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    [owner, name].iter().all(|part| {
        !part.is_empty()
            && part.len() <= 100
            && !matches!(*part, "." | "..")
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    })
}

/// The issue's title: the sender's on one line, unable to mention anyone,
/// or one naming the sending build.
pub fn issue_title(manifest: &Manifest) -> String {
    let title = manifest
        .title
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let title = if title.is_empty() {
        format!(
            "Problem report from {} {}",
            fact(&manifest.kind),
            fact(&manifest.version)
        )
    } else {
        title
    };
    // A zero-width joiner after `@` keeps the text and loses the mention.
    title.replace('@', "@\u{200D}")
}

/// A manifest value for the facts table: plain characters only, so it can
/// leave neither its code span nor its cell.
fn fact(text: &str) -> String {
    let text: String = text
        .trim()
        .chars()
        .take(MAX_FACT)
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+' | ' ') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if text.trim().is_empty() {
        "unknown".into()
    } else {
        text
    }
}

/// `text` as a fenced block inside a quote. The fence is longer than any
/// run of backticks in the text, every line carries the quote marker, and
/// a lone carriage return is a line of its own, so nothing in it is read
/// as Markdown, HTML, a link or a mention.
pub fn quoted_fence(text: &str) -> String {
    let text: String = text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|c| matches!(c, '\n' | '\t') || !c.is_control())
        .collect();
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    let mut out = format!("> {fence}text\n");
    for line in text.trim_end().lines() {
        out.push_str("> ");
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("> ");
    out.push_str(&fence);
    out.push('\n');
    out
}

/// The issue's text: the description, the sending device, links to the
/// committed files with their sizes, and what redaction does not cover.
/// `links` holds each file's page in the repository, in manifest order.
pub fn issue_body(report: &Stored, links: &[Option<String>]) -> String {
    let m = &report.manifest;
    let mut body = String::from("### Description\n\n");
    if m.description.trim().is_empty() {
        body.push_str("_No description._\n");
    } else {
        body.push_str(&quoted_fence(&m.description));
    }
    let network = m
        .network
        .as_deref()
        .map_or_else(|| UNJOINED.to_owned(), |n| fact(&n[..n.len().min(8)]));
    body.push_str("\n### Device\n\n| | |\n|---|---|\n");
    for (label, value) in [
        ("Report", fact(&report.id)),
        ("Device", report.device.short()),
        ("Network", network),
        ("Kind", fact(&m.kind)),
        ("Version", fact(&m.version)),
        ("Commit", fact(&m.commit)),
        ("OS", fact(&m.os)),
        ("Created", utc_time(m.created_at)),
    ] {
        body.push_str(&format!("| {label} | `{value}` |\n"));
    }
    body.push_str("\n### Files\n\n");
    for (i, file) in m.files.iter().enumerate() {
        let size = size(file.raw_len);
        match links.get(i).and_then(Option::as_deref) {
            Some(url) => body.push_str(&format!("- [`{}`]({url}) ({size})\n", file.name)),
            None => body.push_str(&format!("- `{}` ({size})\n", file.name)),
        }
    }
    body.push_str(
        "\n---\n\nThe device redacted this report by pattern before sending it: \
         credentials, tokens, email addresses, device and account names, user \
         paths and addresses. Free text can still hold personal data, so keep \
         this repository private.\n",
    );
    body
}

/// `YYYY-MM-DD HH:MM:SS UTC`.
fn utc_time(secs: u64) -> String {
    let of_day = secs % 86_400;
    format!(
        "{} {:02}:{:02}:{:02} UTC",
        utc_day(secs),
        of_day / 3600,
        of_day / 60 % 60,
        of_day % 60
    )
}

fn size(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..1_048_576 => format!("{:.1} KiB", bytes as f64 / 1024.0),
        _ => format!("{:.1} MiB", bytes as f64 / 1_048_576.0),
    }
}

/// A link target that stays one: http(s), no spaces, no Markdown brackets.
fn safe_url(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && url.len() <= 2048
        && url.bytes().all(|b| {
            b.is_ascii_graphic()
                && !matches!(
                    b,
                    b'<' | b'>' | b'(' | b')' | b'[' | b']' | b'"' | b'`' | b'\\'
                )
        })
}

/// Standard base64 with padding (RFC 4648 §4), as the contents API takes.
pub(super) fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(char::from(TABLE[((n >> (18 - 6 * i)) & 63) as usize]));
            } else {
                out.push('=');
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::report::File;
    use muster_core::DeviceId;

    fn manifest(title: &str, description: &str) -> Manifest {
        Manifest {
            v: 1,
            key: String::new(),
            network: Some("ab".repeat(32)),
            kind: "desktop".into(),
            version: "1.0.0".into(),
            commit: "0000000".into(),
            os: "macos".into(),
            created_at: 1_796_601_600 + 3_723,
            nonce: "00".into(),
            title: title.into(),
            description: description.into(),
            files: vec![
                File {
                    name: "musterd.log".into(),
                    len: 10,
                    raw_len: 12_800,
                },
                File {
                    name: "session-1.md".into(),
                    len: 10,
                    raw_len: 20,
                },
            ],
            payload_sha256: String::new(),
        }
    }

    fn stored(manifest: Manifest) -> Stored {
        Stored {
            id: "0123456789abcdef".into(),
            day: "2026-12-07".into(),
            dir: PathBuf::new(),
            device: DeviceId::from_hex(&"cd".repeat(32)).unwrap(),
            received_at: 0,
            manifest,
            files: vec![
                ("musterd.log".into(), "SECRET-FILE-TEXT one\n".into()),
                ("session-1.md".into(), "SECRET-FILE-TEXT two\n".into()),
            ],
        }
    }

    #[test]
    fn base64_matches_rfc_4648() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(plain.as_bytes()), encoded);
        }
        assert_eq!(base64(&[0xfb, 0xff, 0xbf]), "+/+/");
    }

    #[test]
    fn titles_lose_mentions_and_lines_and_fall_back_to_the_build() {
        let title = issue_title(&manifest("Ping @octo-team\nand\t@admin\u{7}", ""));
        assert_eq!(title, "Ping @\u{200D}octo-team and @\u{200D}admin");
        assert_eq!(
            issue_title(&manifest("  ", "")),
            "Problem report from desktop 1.0.0"
        );
        let mut hostile = manifest("", "");
        hostile.kind = "@everyone <b>".into();
        hostile.version = "`1|2`".into();
        let title = issue_title(&hostile);
        assert_eq!(title, "Problem report from _everyone _b_ _1_2_");
        assert!(!title.contains('@'));
    }

    #[test]
    fn descriptions_are_fenced_past_their_backticks_inside_a_quote() {
        let text = "Steps:\n```\n@octo [link](https://example.com) <img src=x>\r@admin\r\n````\n";
        let fenced = quoted_fence(text);
        assert!(fenced.starts_with("> `````text\n"), "{fenced}");
        assert!(fenced.ends_with("\n> `````\n"), "{fenced}");
        for line in fenced.lines() {
            assert!(line.starts_with("> "), "unquoted line {line:?}");
        }
        assert!(fenced.contains("> @admin\n"), "{fenced}");
        assert_eq!(quoted_fence("plain"), "> ```text\n> plain\n> ```\n");
    }

    #[test]
    fn the_issue_body_lists_facts_and_links_but_never_file_text() {
        let report = stored(manifest("Send stalls", "It stalls.\n\nTwice."));
        let links = [
            Some("https://github.example.com/o/r/blob/main/reports/x/musterd.log".to_owned()),
            Some("javascript:alert(1)".to_owned()).filter(|u| safe_url(u)),
        ];
        let body = issue_body(&report, &links);
        assert!(
            body.starts_with("### Description\n\n> ```text\n> It stalls.\n> \n> Twice.\n> ```\n")
        );
        for row in [
            "| Report | `0123456789abcdef` |",
            "| Device | `cdcdcdcd` |",
            "| Network | `abababab` |",
            "| Kind | `desktop` |",
            "| Version | `1.0.0` |",
            "| Commit | `0000000` |",
            "| OS | `macos` |",
            "| Created | `2026-12-07 01:02:03 UTC` |",
        ] {
            assert!(body.contains(row), "{row} missing from\n{body}");
        }
        assert!(body.contains(
            "- [`musterd.log`](https://github.example.com/o/r/blob/main/reports/x/musterd.log) (12.5 KiB)\n"
        ));
        assert!(body.contains("- `session-1.md` (20 B)\n"));
        assert!(body.contains("keep this repository private"));
        assert!(!body.contains("SECRET-FILE-TEXT"));
        let mut unjoined = manifest("", "");
        unjoined.network = None;
        let body = issue_body(&stored(unjoined), &[]);
        assert!(body.contains("_No description._") && body.contains("| Network | `unjoined` |"));
    }

    #[test]
    fn paths_repositories_and_links_are_checked() {
        assert_eq!(
            content_path("2026-12-07", "0123456789abcdef", "musterd.log"),
            "reports/2026-12-07/0123456789abcdef/musterd.log"
        );
        assert!(valid_repo("example-owner/muster-reports") && valid_repo("a.b/c_d"));
        for bad in [
            "owner",
            "owner/",
            "/name",
            "a/b/c",
            "../name",
            "owner/na me",
            "owner/..",
        ] {
            assert!(!valid_repo(bad), "{bad}");
        }
        assert!(safe_url("https://github.example.com/o/r/issues/7"));
        for bad in ["javascript:x", "https://a b", "https://x/)[y](z", "ftp://x"] {
            assert!(!safe_url(bad), "{bad}");
        }
        assert_eq!(size(1023), "1023 B");
        assert_eq!(size(3 << 20), "3.0 MiB");
    }

    #[test]
    fn the_publisher_refuses_plain_http_and_never_shows_its_token() {
        let repo = "example-owner/muster-reports";
        assert!(GitHub::new("http://api.github.example.com", repo, "synthetic").is_err());
        assert!(GitHub::new(DEFAULT_API, "nope", "synthetic").is_err());
        assert!(GitHub::new(DEFAULT_API, repo, "  ").is_err());
        assert!(GitHub::new(DEFAULT_API, repo, "bad\ntoken").is_err());
        let github = GitHub::new("http://127.0.0.1:9/", repo, "synthetic-token").unwrap();
        assert_eq!(github.api(), "http://127.0.0.1:9");
        let shown = format!("{github:?}");
        assert!(
            shown.contains(repo) && !shown.contains("synthetic-token"),
            "{shown}"
        );
    }
}
