//! One-time setup of the GitHub App that files problem reports (ADR 0395).
//!
//! The owner forwards a local port to the collector over SSH and opens
//! [`PAGE`]. Its button sends GitHub a manifest: an App named
//! `muster-reports-<hex>`, private, with write access to contents and
//! issues and no webhook. GitHub creates it and sends the browser back to
//! [`CALLBACK`] with a one-time code, which the collector exchanges for the
//! App's id and private key ([`super::github_app`]). The browser then goes
//! to the App's installation page, and GitHub returns it to [`INSTALLED`]
//! once the owner has picked the repository.
//!
//! nginx does not forward these paths. The collector also answers them
//! only on its plain loopback listener, only to a request with a loopback
//! `Host` and no proxy headers, and only while no App is saved.

use std::fmt;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use http_body_util::Full;
use hyper::body::Bytes;
use hyper::header::{HeaderValue, LOCATION};
use hyper::{Request, Response, StatusCode};
use serde::Deserialize;
use serde_json::json;

use super::Collector;
use super::github::{self, GitHub};
use super::github_app::{self, App, CREDENTIALS, Credentials};

/// The page the owner opens.
pub const PAGE: &str = "/setup/github";
/// Where GitHub sends the browser after creating the App.
pub const CALLBACK: &str = "/setup/github/callback";
/// Where GitHub sends the browser after the App is installed.
pub const INSTALLED: &str = "/setup/github/installed";
/// Where GitHub's web pages are.
pub const DEFAULT_WEB: &str = "https://github.com";
/// How long a setup page's button stays good.
const STATE_LIFE: Duration = Duration::from_secs(3600);
/// Headers a proxy adds; a request carrying one did not come over the
/// tunnel.
const PROXY_HEADERS: [&str; 5] = [
    "x-real-ip",
    "x-forwarded-for",
    "x-forwarded-host",
    "forwarded",
    "cf-connecting-ip",
];

/// Where reports go, and the setup page's one outstanding `state`.
pub struct Setup {
    api: String,
    web: String,
    repo: String,
    state: Mutex<Option<(String, Instant)>>,
}

impl fmt::Debug for Setup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Setup")
            .field("api", &self.api)
            .field("web", &self.web)
            .field("repo", &self.repo)
            .finish_non_exhaustive()
    }
}

impl Setup {
    /// `api` and `web` are https (http to loopback for tests); `repo` is
    /// `owner/name`.
    pub fn new(api: &str, web: &str, repo: &str) -> Result<Self, String> {
        let api = github::check_api(api)?;
        let web = web.trim().trim_end_matches('/');
        crate::upload::check_url(web)
            .map_err(|_| format!("GitHub web {web:?}: https only (http to loopback for tests)"))?;
        let repo = repo.trim();
        if !github::valid_repo(repo) {
            return Err(format!("GitHub repository {repo:?}: expected owner/name"));
        }
        Ok(Self {
            api,
            web: web.to_owned(),
            repo: repo.to_owned(),
            state: Mutex::new(None),
        })
    }

    pub fn repo(&self) -> &str {
        &self.repo
    }

    pub fn api(&self) -> &str {
        &self.api
    }
}

#[derive(Deserialize)]
struct Converted {
    id: u64,
    slug: String,
    pem: String,
}

/// Answers the setup paths, or 404 to anything not local.
pub(super) async fn handle<B>(
    request: Request<B>,
    collector: Arc<Collector>,
    source: Option<IpAddr>,
) -> Response<Full<Bytes>> {
    let Some(setup) = collector.options.setup.clone() else {
        return not_found();
    };
    // `source` is set only on a TLS listener, which faces the network.
    let Some(host) = local_host(&request).filter(|_| source.is_none()) else {
        return not_found();
    };
    let query = request.uri().query().unwrap_or("").to_owned();
    match request.uri().path() {
        PAGE => page(&setup, &collector, &host).await,
        CALLBACK => callback(&setup, &collector, &query).await,
        INSTALLED => installed(&setup, &collector).await,
        _ => not_found(),
    }
}

async fn page(setup: &Setup, collector: &Collector, host: &str) -> Response<Full<Bytes>> {
    if let Some(github) = collector.publisher().filter(|g| g.app().is_some()) {
        return status(setup, &github).await;
    }
    if collector.options.root.join(CREDENTIALS).exists() {
        return html(
            StatusCode::CONFLICT,
            "Not set up",
            &format!(
                "<p>{} exists but did not load; <code>journalctl -u muster-logs</code> says why. \
                 Remove it and restart the collector to set up again.</p>",
                escape(CREDENTIALS)
            ),
        );
    }
    let state = hex::encode(rand::random::<[u8; 16]>());
    *setup.state.lock().unwrap() = Some((state.clone(), Instant::now()));
    let manifest = manifest(setup, host, &hex::encode(rand::random::<[u8; 3]>()));
    let owner = setup.repo.split_once('/').map_or("", |(owner, _)| owner);
    let form = |action: &str, label: &str| {
        format!(
            "<form method=\"post\" action=\"{}\">\
             <input type=\"hidden\" name=\"manifest\" value=\"{}\">\
             <button type=\"submit\">{}</button></form>",
            escape(action),
            escape(&manifest.to_string()),
            escape(label)
        )
    };
    let mut body = format!(
        "<p>Problem reports go to <b>{repo}</b>. This creates a private GitHub App that may \
         write contents and issues, and nothing else. GitHub hands its key to the collector; \
         nobody copies a token.</p>",
        repo = escape(&setup.repo)
    );
    body.push_str(&form(
        &format!("{}/settings/apps/new?state={state}", setup.web),
        &format!("Create the App under my account ({owner})"),
    ));
    body.push_str(&format!(
        "<p>If {owner} is an organization, create it there instead:</p>",
        owner = escape(owner)
    ));
    body.push_str(&form(
        &format!(
            "{}/organizations/{owner}/settings/apps/new?state={state}",
            setup.web
        ),
        &format!("Create the App under the organization {owner}"),
    ));
    body.push_str(
        "<p>Next, GitHub asks where to install it: choose <b>Only select repositories</b> and \
         this repository. This page's button works once, for an hour.</p>",
    );
    html(StatusCode::OK, "Set up problem reports", &body)
}

/// The App GitHub is asked to create. Names are global on GitHub, so the
/// name carries a random suffix.
fn manifest(setup: &Setup, host: &str, suffix: &str) -> serde_json::Value {
    let home = format!("{}/{}", setup.web, setup.repo);
    json!({
        "name": format!("muster-reports-{suffix}"),
        "description": format!("Files Muster problem reports in {}.", setup.repo),
        "url": home,
        "redirect_url": format!("http://{host}{CALLBACK}"),
        "setup_url": format!("http://{host}{INSTALLED}"),
        "public": false,
        "default_permissions": {
            "contents": "write",
            "issues": "write",
            "metadata": "read",
        },
        "default_events": [],
        "hook_attributes": { "url": home, "active": false },
    })
}

async fn callback(setup: &Setup, collector: &Collector, query: &str) -> Response<Full<Bytes>> {
    let (Some(code), Some(state)) = (param(query, "code"), param(query, "state")) else {
        return html(
            StatusCode::BAD_REQUEST,
            "Not set up",
            "<p>GitHub's answer had no code.</p>",
        );
    };
    {
        let mut held = setup.state.lock().unwrap();
        match held.as_ref() {
            Some((expected, at)) if expected == state && at.elapsed() < STATE_LIFE => {
                *held = None;
            }
            _ => {
                return html(
                    StatusCode::FORBIDDEN,
                    "Not set up",
                    &format!(
                        "<p>This answer does not match the setup page, or the page is over an \
                         hour old. <a href=\"{PAGE}\">Start again</a>.</p>"
                    ),
                );
            }
        }
    }
    let credentials = match convert(setup, code).await {
        Ok(credentials) => credentials,
        Err(reason) => {
            log::warn!("GitHub App setup: {reason}");
            return html(
                StatusCode::BAD_GATEWAY,
                "Not set up",
                &format!(
                    "<p>{}. <a href=\"{PAGE}\">Start again</a>.</p>",
                    escape(&reason)
                ),
            );
        }
    };
    let app = match App::new(&credentials) {
        Ok(app) => app,
        Err(reason) => {
            log::warn!("GitHub App setup: {reason}");
            return html(StatusCode::BAD_GATEWAY, "Not set up", &escape(&reason));
        }
    };
    let root = collector.options.root.clone();
    let saved = credentials.clone();
    match tokio::task::spawn_blocking(move || github_app::save(&root, &saved)).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => {
            log::warn!("GitHub App setup: saving {CREDENTIALS}: {error}");
            let why = if error.kind() == std::io::ErrorKind::AlreadyExists {
                "An App is already saved; this one was not kept"
            } else {
                "The collector could not save the App"
            };
            return html(
                StatusCode::CONFLICT,
                "Not set up",
                &format!("<p>{why}.</p>"),
            );
        }
        Err(error) => {
            log::warn!("GitHub App setup: {error}");
            return html(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Not set up",
                "<p>Internal error.</p>",
            );
        }
    }
    let github = match GitHub::with_app(&setup.api, &setup.repo, app) {
        Ok(github) => github,
        Err(reason) => {
            return html(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Not set up",
                &escape(&reason),
            );
        }
    };
    collector.set_publisher(Arc::new(github));
    log::info!(
        "problem reports: GitHub App {} (id {}) set up for {}; waiting for its installation",
        credentials.slug,
        credentials.id,
        setup.repo
    );
    let mut response = html(
        StatusCode::SEE_OTHER,
        "Install the App",
        "<p>Continue on GitHub to install the App.</p>",
    );
    if let Ok(location) = HeaderValue::from_str(&install_url(setup, &credentials.slug)) {
        response.headers_mut().insert(LOCATION, location);
    }
    response
}

/// Exchanges GitHub's one-time code for the App it created.
async fn convert(setup: &Setup, code: &str) -> Result<Credentials, String> {
    let url = format!("{}/app-manifests/{code}/conversions", setup.api);
    let response = github::client()?.post(url).send().await.map_err(|e| {
        log::warn!("GitHub manifest conversion: {e}");
        "GitHub did not answer".to_owned()
    })?;
    let status = response.status();
    let bytes = response.bytes().await.map_err(|e| format!("GitHub: {e}"))?;
    if !status.is_success() {
        log::warn!(
            "GitHub manifest conversion: {status}: {}",
            github::message(&bytes)
        );
        return Err(format!("GitHub refused the code ({status})"));
    }
    let converted: Converted = serde_json::from_slice(&bytes)
        .map_err(|_| "GitHub's answer had no App in it".to_owned())?;
    Ok(Credentials {
        id: converted.id,
        slug: converted.slug,
        pem: converted.pem,
    })
}

async fn installed(setup: &Setup, collector: &Collector) -> Response<Full<Bytes>> {
    match collector.publisher().filter(|g| g.app().is_some()) {
        Some(github) => status(setup, &github).await,
        None => html(
            StatusCode::NOT_FOUND,
            "Not set up",
            &format!("<p>No GitHub App is set up yet. <a href=\"{PAGE}\">Set one up</a>.</p>"),
        ),
    }
}

/// Whether the saved App is installed on the repository.
async fn status(setup: &Setup, github: &GitHub) -> Response<Full<Bytes>> {
    let slug = github.app().map(App::slug).unwrap_or_default();
    match github.installation().await {
        Ok(_) => {
            log::info!(
                "problem reports: GitHub App {slug} is installed on {}",
                setup.repo
            );
            html(
                StatusCode::OK,
                "Problem reports are set up",
                &format!(
                    "<p>Reports are filed in <b>{repo}</b> by <b>{slug}[bot]</b>. \
                     You can close this page and the SSH tunnel.</p>",
                    repo = escape(&setup.repo),
                    slug = escape(slug)
                ),
            )
        }
        Err(reason) => html(
            StatusCode::CONFLICT,
            "Install the App",
            &format!(
                "<p>{reason}.</p><p><a href=\"{url}\">Install {slug}</a>: choose \
                 <b>Only select repositories</b> and <b>{repo}</b>, then come back here.</p>",
                reason = escape(&reason),
                url = escape(&install_url(setup, slug)),
                slug = escape(slug),
                repo = escape(&setup.repo)
            ),
        ),
    }
}

fn install_url(setup: &Setup, slug: &str) -> String {
    format!("{}/apps/{slug}/installations/new", setup.web)
}

/// The request's `Host` when it names this host's loopback and no proxy
/// handled the request.
fn local_host<B>(request: &Request<B>) -> Option<String> {
    let headers = request.headers();
    if PROXY_HEADERS.iter().any(|name| headers.contains_key(*name)) {
        return None;
    }
    let host = headers.get(hyper::header::HOST)?.to_str().ok()?;
    let (name, port) = match host.strip_prefix("[::1]") {
        Some(port) => ("[::1]", port),
        None => host.find(':').map_or((host, ""), |i| host.split_at(i)),
    };
    let port_ok = port.is_empty()
        || port
            .strip_prefix(':')
            .is_some_and(|p| p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok());
    (matches!(name, "127.0.0.1" | "localhost" | "[::1]") && port_ok).then(|| host.to_owned())
}

/// A query parameter made only of letters, digits, `-` and `_`.
fn param<'a>(query: &'a str, name: &str) -> Option<&'a str> {
    query
        .split('&')
        .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
        .filter(|value| {
            !value.is_empty()
                && value.len() <= 128
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
}

fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn not_found() -> Response<Full<Bytes>> {
    super::reply(StatusCode::NOT_FOUND, "not found\n")
}

fn html(status: StatusCode, title: &str, body: &str) -> Response<Full<Bytes>> {
    let page = format!(
        "<!doctype html><html lang=\"en\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width\"><title>{title}</title>\
         <style>body{{font:16px/1.5 system-ui,sans-serif;max-width:40em;margin:3em auto;padding:0 1em}}\
         button{{font:inherit;padding:.4em 1em;margin:.2em 0}}</style></head>\
         <body><h1>{title}</h1>{body}</body></html>",
        title = escape(title)
    );
    let mut response = super::reply(status, page);
    let headers = response.headers_mut();
    for (name, value) in [
        ("content-type", "text/html; charset=utf-8"),
        ("cache-control", "no-store"),
        ("referrer-policy", "no-referrer"),
        ("x-frame-options", "DENY"),
        (
            "content-security-policy",
            "default-src 'none'; style-src 'unsafe-inline'; form-action https:; frame-ancestors 'none'",
        ),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::Options;

    fn request(host: &str, extra: Option<(&str, &str)>) -> Request<()> {
        let mut builder = Request::get(PAGE).header("host", host);
        if let Some((name, value)) = extra {
            builder = builder.header(name, value);
        }
        builder.body(()).unwrap()
    }

    #[test]
    fn only_loopback_hosts_without_proxy_headers_are_local() {
        for host in [
            "127.0.0.1:9180",
            "localhost:8000",
            "[::1]:9180",
            "127.0.0.1",
        ] {
            assert_eq!(local_host(&request(host, None)).as_deref(), Some(host));
        }
        for host in [
            "muster-logs-cdn.linsheng.dev",
            "127.0.0.1.example.com",
            "127.0.0.1:",
            "127.0.0.1:91800",
            "localhost:80/x",
            "[::1]x",
        ] {
            assert_eq!(local_host(&request(host, None)), None, "{host}");
        }
        for header in PROXY_HEADERS {
            assert_eq!(
                local_host(&request("127.0.0.1:9180", Some((header, "192.0.2.1")))),
                None,
                "{header}"
            );
        }
    }

    #[test]
    fn query_values_are_plain() {
        let query = "code=ab12-CD_3&state=0f0f&x=1";
        assert_eq!(param(query, "code"), Some("ab12-CD_3"));
        assert_eq!(param(query, "state"), Some("0f0f"));
        assert_eq!(param("code=a%2Fb", "code"), None);
        assert_eq!(param("code=", "code"), None);
        assert_eq!(param("xcode=1", "code"), None);
    }

    #[test]
    fn the_manifest_asks_for_contents_and_issues_only_and_returns_to_the_tunnel() {
        let setup = Setup::new(
            "https://api.github.example.com",
            "https://github.example.com",
            "example-owner/muster-reports",
        )
        .unwrap();
        let manifest = manifest(&setup, "127.0.0.1:9180", "0a1b2c");
        assert_eq!(manifest["name"], "muster-reports-0a1b2c");
        assert_eq!(manifest["public"], false);
        assert_eq!(
            manifest["default_permissions"],
            json!({ "contents": "write", "issues": "write", "metadata": "read" })
        );
        assert_eq!(manifest["hook_attributes"]["active"], false);
        assert_eq!(
            manifest["redirect_url"],
            "http://127.0.0.1:9180/setup/github/callback"
        );
        assert_eq!(
            manifest["setup_url"],
            "http://127.0.0.1:9180/setup/github/installed"
        );
        assert!(
            Setup::new(
                "http://api.github.example.com",
                DEFAULT_WEB,
                "example-owner/muster-reports"
            )
            .is_err()
        );
        assert!(Setup::new(github::DEFAULT_API, DEFAULT_WEB, "nope").is_err());
    }

    #[tokio::test]
    async fn setup_paths_are_hidden_without_setup_or_from_a_tls_listener() {
        let root = tempfile::tempdir().unwrap();
        let collector = Arc::new(Collector::new(Options::new(root.path().into())));
        let off = handle(request("127.0.0.1:9180", None), collector, None).await;
        assert_eq!(off.status(), StatusCode::NOT_FOUND);

        let mut options = Options::new(root.path().into());
        options.setup = Some(Arc::new(
            Setup::new(
                github::DEFAULT_API,
                DEFAULT_WEB,
                "example-owner/muster-reports",
            )
            .unwrap(),
        ));
        let collector = Arc::new(Collector::new(options));
        let tls = handle(
            request("127.0.0.1:9180", None),
            collector.clone(),
            Some("198.51.100.7".parse().unwrap()),
        )
        .await;
        assert_eq!(tls.status(), StatusCode::NOT_FOUND);
        let page = handle(request("127.0.0.1:9180", None), collector, None).await;
        assert_eq!(page.status(), StatusCode::OK);
        assert_eq!(page.headers()["content-type"], "text/html; charset=utf-8");
    }
}
