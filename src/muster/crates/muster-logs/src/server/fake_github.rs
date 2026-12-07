//! A fake GitHub REST API on loopback for the collector's tests: the
//! contents and issues endpoints, and the GitHub App endpoints (manifest
//! conversion, installation lookup, installation tokens) that check each
//! JWT against the test key. Nothing here reaches GitHub.

use std::convert::Infallible;
use std::sync::{Arc, Mutex};

use http_body_util::{BodyExt, Full};
use hyper::body::{Bytes, Incoming};
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use super::github_app::tests::{credentials, test_pem, verify};
use super::reply;

pub const REPO: &str = "example-owner/muster-reports";
pub const TOKEN: &str = "synthetic-token";
pub const ISSUE_URL: &str = "https://github.example.com/example-owner/muster-reports/issues/7";
/// The one code the fake converts into an App.
pub const CODE: &str = "fixture-code";
pub const INSTALLATION: u64 = 77;
pub const APP_TOKEN: &str = "synthetic-installation-token";

/// One request the fake GitHub API took.
#[derive(Debug)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub headers: hyper::HeaderMap,
    pub body: Value,
}

impl Seen {
    pub fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .map_or("", |v| v.to_str().unwrap_or(""))
    }
}

#[derive(Clone, Copy, Default)]
pub struct Fake {
    /// Answer 422 to an issue that names labels.
    pub refuse_labels: bool,
    /// Answer 500 to every issue.
    pub fail_issues: bool,
    /// The App is not installed on the repository.
    pub not_installed: bool,
}

pub type Log = Arc<Mutex<Vec<Seen>>>;

pub async fn fake_github(fake: Fake) -> (String, Log) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let log: Log = Arc::default();
    let seen = log.clone();
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let seen = seen.clone();
            tokio::spawn(async move {
                let service = hyper::service::service_fn(move |request| {
                    let seen = seen.clone();
                    async move { Ok::<_, Infallible>(answer(request, &seen, fake).await) }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    (base, log)
}

/// Whether the request carries a JWT that the test App's key signed and
/// that has not expired.
fn app_jwt(seen: &Seen) -> bool {
    let Some(jwt) = seen.header("authorization").strip_prefix("Bearer ") else {
        return false;
    };
    verify(jwt, test_pem()).is_some_and(|claims| {
        claims["iss"] == credentials().id
            && claims["exp"].as_u64() > Some(crate::report::now_secs())
    })
}

async fn answer(request: Request<Incoming>, seen: &Log, fake: Fake) -> Response<Full<Bytes>> {
    let method = request.method().to_string();
    let path = request.uri().path().to_owned();
    let headers = request.headers().clone();
    let bytes = request.into_body().collect().await.unwrap().to_bytes();
    let body: Value = serde_json::from_slice(&bytes).unwrap_or_default();
    let labelled = body.get("labels").is_some();
    let this = Seen {
        method: method.clone(),
        path: path.clone(),
        headers,
        body,
    };
    let signed = app_jwt(&this);
    seen.lock().unwrap().push(this);
    let not_found = (StatusCode::NOT_FOUND, json!({ "message": "Not Found" }));
    let unsigned = (
        StatusCode::UNAUTHORIZED,
        json!({ "message": "A JSON web token could not be decoded" }),
    );
    let (status, json) = match (method.as_str(), path.as_str()) {
        ("POST", p) if p == format!("/app-manifests/{CODE}/conversions") => {
            let app = credentials();
            (
                StatusCode::CREATED,
                json!({
                    "id": app.id,
                    "slug": app.slug,
                    "pem": app.pem,
                    "owner": { "login": "example-owner" },
                    "client_secret": "synthetic-client-secret",
                    "webhook_secret": null,
                }),
            )
        }
        ("POST", p) if p.starts_with("/app-manifests/") => not_found,
        ("GET", p) if p == format!("/repos/{REPO}/installation") => {
            if !signed {
                unsigned
            } else if fake.not_installed {
                not_found
            } else {
                (StatusCode::OK, json!({ "id": INSTALLATION }))
            }
        }
        ("POST", p) if p == format!("/app/installations/{INSTALLATION}/access_tokens") => {
            if signed {
                (
                    StatusCode::CREATED,
                    json!({ "token": APP_TOKEN, "expires_at": "2099-01-01T00:00:00Z" }),
                )
            } else {
                unsigned
            }
        }
        (method, path) => {
            let rest = path.strip_prefix(&format!("/repos/{REPO}/")).unwrap_or("");
            match (method, rest) {
                ("PUT", rest) if rest.starts_with("contents/") => (
                    StatusCode::CREATED,
                    json!({ "content": { "html_url": format!(
                        "https://github.example.com/{REPO}/blob/main/{}",
                        &rest["contents/".len()..]
                    ) } }),
                ),
                ("POST", "issues") if fake.fail_issues => (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    json!({ "message": "Server Error" }),
                ),
                ("POST", "issues") if fake.refuse_labels && labelled => (
                    StatusCode::UNPROCESSABLE_ENTITY,
                    json!({ "message": "Validation Failed" }),
                ),
                ("POST", "issues") => (
                    StatusCode::CREATED,
                    json!({ "html_url": ISSUE_URL, "number": 7 }),
                ),
                _ => not_found,
            }
        }
    };
    reply(status, json.to_string())
}
