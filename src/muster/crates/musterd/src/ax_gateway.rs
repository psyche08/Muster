//! The AX agent's loopback gateway (archived ADR 0534 D3). The addon talks to
//! `http://127.0.0.1:<port>` with a session token; musterd swaps in the
//! owner's real key and forwards the request to the configured API root,
//! so the key never leaves musterd and the addon never holds it. Only the
//! versioned API is forwarded, without the caller's credentials or
//! cookies, redirects are not followed, and replies stream back as they
//! arrive. Nothing about a request's body or headers is logged.

use std::convert::Infallible;
use std::net::{Ipv4Addr, SocketAddr};
use std::pin::Pin;
use std::sync::{Arc, Mutex, OnceLock};
use std::task::{Context, Poll};
use std::time::{Duration, Instant, SystemTime};

use crate::llm::gateway::{Answer, Session as RouteSession};
use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited, combinators::BoxBody};
use hyper::body::{Body, Frame, Incoming};
use hyper::{Request, Response, StatusCode};
use muster_agent::ax_agent::{self as rules, Auth};
use muster_llm::wire::Protocol;
use serde_json::{Value, json};
use tokio::sync::Mutex as AsyncMutex;

/// Live sessions at most; opening one more ends the one used least
/// recently.
const MAX_SESSIONS: usize = 32;
/// The largest request body forwarded (a long conversation with images).
const MAX_REQUEST: usize = 32 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The longest an upstream reply may pause between chunks.
const READ_TIMEOUT: Duration = Duration::from_secs(300);
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);

/// Where a session's requests go, and with which key.
pub(crate) struct Upstream {
    pub endpoint: url::Url,
    pub auth: Auth,
    pub key: String,
}

pub(crate) enum Destination {
    Direct(Upstream),
    Managed(RouteSession, Protocol),
}
impl From<Upstream> for Destination {
    fn from(u: Upstream) -> Self {
        Self::Direct(u)
    }
}
pub(crate) fn direct(
    config: rules::Config,
    key: String,
) -> Result<(String, Destination), crate::Error> {
    let endpoint = config.endpoint()?;
    Ok((
        config.model,
        Upstream {
            endpoint,
            auth: config.auth,
            key,
        }
        .into(),
    ))
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Destination::Managed(route, _) = self.upstream.as_ref() {
            route.cancel();
        }
    }
}
struct Session {
    token: String,
    expires: SystemTime,
    /// When a request last named it, or when it was opened.
    used: Instant,
    upstream: Arc<Destination>,
}

type Sessions = Arc<Mutex<Vec<Session>>>;

/// The gateway: started on the first session, then kept for the daemon's
/// life.
#[derive(Default)]
pub(crate) struct Gateway {
    sessions: Sessions,
    port: AsyncMutex<Option<u16>>,
}

impl Gateway {
    pub(crate) async fn owns(&self, port: Option<u16>) -> bool {
        port.is_some() && *self.port.lock().await == port
    }
    /// A new session for `upstream`: the gateway's root URL, the token and
    /// when it expires (Unix seconds).
    pub(crate) async fn open(
        &self,
        upstream: impl Into<Destination>,
    ) -> Result<(String, String, i64), String> {
        let port = {
            let mut port = self.port.lock().await;
            match *port {
                Some(port) => port,
                None => {
                    let started = start(self.sessions.clone()).await?;
                    *port = Some(started);
                    started
                }
            }
        };
        let upstream = upstream.into();
        if let Destination::Managed(route, _) = &upstream {
            let expiry = route.expiration();
            tokio::spawn(async move {
                tokio::select! {
                    _=expiry.cancelled()=>{},
                    _=tokio::time::sleep(rules::SESSION_TTL)=>expiry.cancel(),
                }
            });
        }
        let token = format!("muster-ax-{}", hex::encode(rand::random::<[u8; 32]>()));
        let expires = SystemTime::now() + rules::SESSION_TTL;
        {
            let mut sessions = self.sessions.lock().unwrap();
            let now = SystemTime::now();
            sessions.retain(|s| s.expires > now);
            if sessions.len() >= MAX_SESSIONS
                && let Some(idle) = (0..sessions.len()).min_by_key(|&i| sessions[i].used)
            {
                // A run in progress keeps its session; an idle one makes room.
                sessions.swap_remove(idle);
            }
            sessions.push(Session {
                token: token.clone(),
                expires,
                used: Instant::now(),
                upstream: Arc::new(upstream),
            });
        }
        let unix = expires
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or_default();
        Ok((format!("http://127.0.0.1:{port}"), token, unix))
    }

    /// Ends every session: the key, the endpoint or how the key is sent
    /// changed.
    pub(crate) fn end_all(&self) {
        self.sessions.lock().unwrap().clear();
    }

    /// Ends the session `token` names, if it is live: its run is over.
    /// Whether a live one ended; expired sessions go first, as in `open`.
    pub(crate) fn end(&self, token: &str) -> bool {
        let mut sessions = self.sessions.lock().unwrap();
        let now = SystemTime::now();
        sessions.retain(|session| session.expires > now);
        // Every live token is compared in constant time.
        let mut found = None;
        for (i, session) in sessions.iter().enumerate() {
            if rules::token_matches(token, &session.token) {
                found = Some(i);
            }
        }
        found.map(|i| sessions.swap_remove(i)).is_some()
    }
}

async fn start(sessions: Sessions) -> Result<u16, String> {
    let listener = tokio::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))
        .await
        .map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    log::info!("AX agent gateway: listening on 127.0.0.1:{port}");
    tokio::spawn(async move {
        loop {
            let (stream, peer) = match listener.accept().await {
                Ok(accepted) => accepted,
                Err(error) => {
                    log::warn!("AX agent gateway: accept failed: {error}");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                }
            };
            if !peer.ip().is_loopback() {
                continue;
            }
            let sessions = sessions.clone();
            tokio::spawn(async move {
                let service = hyper::service::service_fn(move |request| {
                    let sessions = sessions.clone();
                    async move { Ok::<_, Infallible>(serve(&sessions, port, request).await) }
                });
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(stream), service)
                    .await;
            });
        }
    });
    Ok(port)
}

type Reply = Response<BoxBody<Bytes, std::io::Error>>;

/// An error in the shape Anthropic's API uses, so the SDK shows it.
fn refuse(status: StatusCode, kind: &str, message: &str) -> Reply {
    let body = serde_json::json!({
        "type": "error",
        "error": {"type": kind, "message": message},
    })
    .to_string();
    let mut reply = Response::new(
        Full::new(Bytes::from(body))
            .map_err(|never| match never {})
            .boxed(),
    );
    *reply.status_mut() = status;
    reply.headers_mut().insert(
        "content-type",
        hyper::header::HeaderValue::from_static("application/json"),
    );
    reply
}

/// The session `request` names, if it is live.
fn session(sessions: &Sessions, request: &Request<Incoming>) -> Option<Arc<Destination>> {
    let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok());
    let token = rules::gateway_token(header("x-api-key"), header("authorization"))?;
    let now = SystemTime::now();
    let mut sessions = sessions.lock().unwrap();
    // Every live token is compared in constant time.
    let mut found = None;
    for session in sessions.iter_mut() {
        if rules::token_matches(token, &session.token) && session.expires > now {
            session.used = Instant::now();
            found = Some(session.upstream.clone());
        }
    }
    found
}

fn document(value: Value) -> Reply {
    Response::builder()
        .header("content-type", "application/json")
        .body(
            Full::new(Bytes::from(value.to_string()))
                .map_err(|never| match never {})
                .boxed(),
        )
        .unwrap()
}
async fn managed(
    route: &RouteSession,
    protocol: Protocol,
    port: u16,
    request: Request<Incoming>,
) -> Reply {
    let deny = || {
        refuse(
            StatusCode::BAD_REQUEST,
            "invalid_request_error",
            "invalid lease request",
        )
    }; // i18n: protocol
    let unsupported = || {
        refuse(
            StatusCode::NOT_FOUND,
            "not_found_error",
            "unsupported capability",
        )
    }; // i18n: protocol
    if !route.authorized() {
        return deny();
    }
    if ["authorization", "x-api-key"]
        .iter()
        .map(|name| request.headers().get_all(*name).iter().count())
        .sum::<usize>()
        != 1
    {
        return deny();
    }
    let uri = request.uri();
    if request.headers().get("host").and_then(|h| h.to_str().ok())
        != Some(format!("127.0.0.1:{port}").as_str())
        || request.headers().get_all("host").iter().count() != 1
        || request.headers().contains_key("upgrade")
        || uri.authority().is_some()
        || uri
            .query()
            .is_some_and(|q| protocol != Protocol::Messages || q != "beta=true")
        || route.expiration().is_cancelled()
    {
        return deny();
    }
    if request.method() == "GET" && uri.path() == "/v1/models" {
        return document(json!({"object":"list","data":[{"id":route.alias,"object":"model"}]}));
    }
    let count = protocol == Protocol::Messages && uri.path() == "/v1/messages/count_tokens";
    if request.method() != "POST" || (!count && uri.path() != protocol.path()) {
        return unsupported();
    }
    // Bound aggregate incoming bodies, even before parsing and queuing.
    // Reserve the maximum for a chunked request without Content-Length.
    static BUFFER: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(64 * 1024 * 1024);
    let reserve = request
        .body()
        .size_hint()
        .exact()
        .unwrap_or(MAX_REQUEST as u64);
    if reserve > MAX_REQUEST as u64 {
        return deny();
    }
    let Ok(_body_budget) = BUFFER.try_acquire_many(reserve.max(4096) as u32) else {
        return refuse(
            StatusCode::TOO_MANY_REQUESTS,
            "rate_limit_error",
            "gateway busy",
        ); // i18n: protocol
    };
    let Ok(Ok(data)) = tokio::time::timeout(
        Duration::from_secs(30),
        Limited::new(request.into_body(), MAX_REQUEST).collect(),
    )
    .await
    else {
        return deny();
    };
    let Ok(body) = serde_json::from_slice::<Value>(&data.to_bytes()) else {
        return deny();
    };
    if body["model"].as_str() != Some(&route.alias)
        || body["stream"].as_bool().is_none() && !body["stream"].is_null()
    {
        return deny();
    }
    if count {
        return route
            .count(body)
            .await
            .map(document)
            .unwrap_or_else(|_| unsupported());
    }
    match route.send(protocol, body).await {
        Ok(Answer::Json(value)) => document(value),
        Ok(Answer::Events(rx)) => Response::builder()
            .header("content-type", "text/event-stream")
            .header("cache-control", "no-store")
            .body(Channel(rx).boxed())
            .unwrap(),
        Err(crate::Error::Invalid(_)) => deny(),
        Err(_) => refuse(StatusCode::BAD_GATEWAY, "api_error", "model unavailable"), // i18n: protocol
    }
}

async fn serve(sessions: &Sessions, port: u16, request: Request<Incoming>) -> Reply {
    // i18n: protocol error for the Agent SDK, not shown in Muster
    if request.headers().contains_key("origin") {
        return refuse(
            StatusCode::FORBIDDEN,
            "permission_error",
            "browsers may not use this endpoint",
        );
    }
    let Some(upstream) = session(sessions, &request) else {
        // i18n: protocol error for the Agent SDK, not shown in Muster
        return refuse(
            StatusCode::UNAUTHORIZED,
            "authentication_error",
            "no live Muster AX agent session; run `muster ax session` again",
        );
    };
    let upstream = match upstream.as_ref() {
        Destination::Direct(u) => u,
        Destination::Managed(route, protocol) => {
            return managed(route, *protocol, port, request).await;
        }
    };
    let path = request.uri().path().to_owned();
    let method = request.method().clone();
    if !rules::gateway_path_allowed(&path) || !matches!(method.as_str(), "GET" | "POST") {
        // i18n: protocol error for the Agent SDK, not shown in Muster
        return refuse(
            StatusCode::NOT_FOUND,
            "not_found_error",
            "only the /v1 API is forwarded",
        );
    }
    let path_and_query = request
        .uri()
        .path_and_query()
        .map(|p| p.as_str().to_owned())
        .unwrap_or(path.clone());
    let Some(url) = rules::gateway_upstream(&upstream.endpoint, &path_and_query) else {
        // i18n: protocol error for the Agent SDK, not shown in Muster
        return refuse(
            StatusCode::NOT_FOUND,
            "not_found_error",
            "only the /v1 API is forwarded",
        );
    };
    let mut headers = reqwest::header::HeaderMap::new();
    for (name, value) in request.headers() {
        if !rules::gateway_drops_header(name.as_str()) {
            headers.append(name.clone(), value.clone());
        }
    }
    let (name, value) = upstream.auth.header(&upstream.key);
    match reqwest::header::HeaderValue::from_str(&value) {
        Ok(mut value) => {
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        // i18n: protocol error for the Agent SDK, not shown in Muster
        Err(_) => {
            return refuse(
                StatusCode::BAD_GATEWAY,
                "api_error",
                "the saved key is not a valid header",
            );
        }
    }
    let body = match Limited::new(request.into_body(), MAX_REQUEST)
        .collect()
        .await
    {
        Ok(body) => body.to_bytes(),
        // i18n: protocol error for the Agent SDK, not shown in Muster
        Err(_) => {
            return refuse(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request_too_large",
                "the request is too large",
            );
        }
    };
    let client = match client() {
        Ok(client) => client,
        Err(error) => return refuse(StatusCode::BAD_GATEWAY, "api_error", &error),
    };
    let sent = client
        .request(method.clone(), url)
        .headers(headers)
        .body(body)
        .send()
        .await;
    let mut upstream_reply = match sent {
        Ok(reply) => reply,
        Err(error) => {
            // Never the reqwest error itself: it could carry the URL.
            let cause = crate::cloud_http::transport_cause(&error);
            log::info!("AX agent gateway: {method} {path} failed: {cause}");
            // i18n: protocol error for the Agent SDK, not shown in Muster
            return refuse(
                StatusCode::BAD_GATEWAY,
                "api_error",
                &format!("the API could not be reached: {cause}"),
            );
        }
    };
    let status = upstream_reply.status();
    log::info!("AX agent gateway: {method} {path} -> {}", status.as_u16());
    let mut reply = Response::builder().status(status.as_u16());
    for (name, value) in upstream_reply.headers() {
        if !rules::gateway_drops_header(name.as_str()) {
            reply = reply.header(name.as_str(), value.as_bytes());
        }
    }
    let (sender, receiver) = tokio::sync::mpsc::channel(16);
    tokio::spawn(async move {
        loop {
            let next = match upstream_reply.chunk().await {
                Ok(Some(chunk)) => Ok(chunk),
                Ok(None) => break,
                Err(error) => Err(std::io::Error::other(crate::cloud_http::transport_cause(
                    &error,
                ))),
            };
            let failed = next.is_err();
            if sender.send(next).await.is_err() || failed {
                break;
            }
        }
    });
    reply.body(Channel(receiver).boxed()).unwrap_or_else(|_| {
        refuse(
            StatusCode::BAD_GATEWAY,
            "api_error",
            "the reply could not be relayed",
        )
    })
}

/// A reply body fed chunk by chunk.
struct Channel(tokio::sync::mpsc::Receiver<Result<Bytes, std::io::Error>>);

impl Body for Channel {
    type Data = Bytes;
    type Error = std::io::Error;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, std::io::Error>>> {
        self.0
            .poll_recv(cx)
            .map(|next| next.map(|chunk| chunk.map(Frame::data)))
    }
}

fn client() -> Result<&'static reqwest::Client, String> {
    static CLIENT: OnceLock<Result<reqwest::Client, String>> = OnceLock::new();
    CLIENT
        .get_or_init(|| {
            // Plain HTTP only reaches a loopback endpoint: Shared Rust
            // checked the API root when it was saved and again here.
            let builder = reqwest::Client::builder()
                .connect_timeout(CONNECT_TIMEOUT)
                .read_timeout(READ_TIMEOUT)
                .redirect(reqwest::redirect::Policy::none());
            crate::cloud_http::with_platform_trust(builder)
                .and_then(|b| Ok(b.build()?))
                // i18n: diagnostic detail inside a settings message
                .map_err(|_| "the HTTPS client could not be set up".to_owned())
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// Asks the API root whether `key` works: `GET /v1/models`. The status,
/// or why it could not be asked.
pub(crate) async fn probe(endpoint: &url::Url, auth: Auth, key: &str) -> Result<u16, String> {
    let (name, value) = auth.header(key);
    let mut value = reqwest::header::HeaderValue::from_str(&value)
        // i18n: diagnostic detail inside a settings message
        .map_err(|_| "the saved key is not a valid header".to_owned())?;
    value.set_sensitive(true);
    // i18n: diagnostic detail inside a settings message
    let url = rules::gateway_upstream(endpoint, "/v1/models")
        .ok_or_else(|| "the API root has no /v1/models".to_owned())?;
    let reply = client()?
        .get(url)
        .header(name, value)
        .header("anthropic-version", "2023-06-01")
        .timeout(PROBE_TIMEOUT)
        .send()
        .await
        .map_err(|error| crate::cloud_http::transport_cause(&error))?;
    Ok(reply.status().as_u16())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in API on loopback that records what reached it.
    async fn upstream() -> (url::Url, tokio::sync::mpsc::Receiver<String>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (seen, rx) = tokio::sync::mpsc::channel(4);
        tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let seen = seen.clone();
                tokio::spawn(async move {
                    let mut buffer = vec![0u8; 65536];
                    let n = stream.read(&mut buffer).await.unwrap_or(0);
                    let _ = seen
                        .send(String::from_utf8_lossy(&buffer[..n]).into_owned())
                        .await;
                    let body = "data: one\n\ndata: two\n\n";
                    let reply = format!(
                        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nset-cookie: s=1\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(reply.as_bytes()).await;
                });
            }
        });
        (
            url::Url::parse(&format!("http://127.0.0.1:{port}/api")).unwrap(),
            rx,
        )
    }

    fn plain() -> reqwest::Client {
        reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap()
    }

    #[tokio::test]
    async fn a_session_token_is_swapped_for_the_owners_key() {
        let (endpoint, mut seen) = upstream().await;
        let gateway = Gateway::default();
        let (base, token, expires) = gateway
            .open(Upstream {
                endpoint,
                auth: Auth::ApiKey,
                key: "owner-secret".into(),
            })
            .await
            .unwrap();
        assert!(base.starts_with("http://127.0.0.1:"));
        assert!(expires > 0);
        let reply = plain()
            .post(format!("{base}/v1/messages?beta=true"))
            .header("x-api-key", &token)
            .header("anthropic-version", "2023-06-01")
            .header("cookie", "c=1")
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(reply.status(), 200);
        assert!(reply.headers().get("set-cookie").is_none());
        assert_eq!(reply.text().await.unwrap(), "data: one\n\ndata: two\n\n");
        let request = seen.recv().await.unwrap().to_ascii_lowercase();
        assert!(
            request.starts_with("post /api/v1/messages?beta=true "),
            "{request}"
        );
        assert!(request.contains("x-api-key: owner-secret"));
        assert!(request.contains("anthropic-version: 2023-06-01"));
        assert!(!request.contains(&token));
        assert!(!request.contains("cookie"));
    }

    /// The status line's code for `POST {path}` sent byte for byte.
    async fn raw_status(base: &str, path: &str, token: &str) -> u16 {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let address = base.trim_start_matches("http://");
        let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
        let request = format!(
            "POST {path} HTTP/1.1\r\nhost: {address}\r\nauthorization: Bearer {token}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut reply = Vec::new();
        stream.read_to_end(&mut reply).await.unwrap();
        let reply = String::from_utf8_lossy(&reply);
        reply
            .split(' ')
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or_else(|| panic!("no status line: {reply}"))
    }

    #[tokio::test]
    async fn no_token_a_wrong_path_or_a_browser_gets_nothing() {
        let (endpoint, mut seen) = upstream().await;
        let gateway = Gateway::default();
        let (base, token, _) = gateway
            .open(Upstream {
                endpoint,
                auth: Auth::Bearer,
                key: "owner-secret".into(),
            })
            .await
            .unwrap();
        let client = plain();
        let no_token = client
            .post(format!("{base}/v1/messages"))
            .send()
            .await
            .unwrap();
        assert_eq!(no_token.status(), 401);
        let wrong = client
            .post(format!("{base}/v1/messages"))
            .header("x-api-key", "muster-ax-guess")
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), 401);
        let outside = client
            .get(format!("{base}/admin"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(outside.status(), 404);
        let browser = client
            .post(format!("{base}/v1/messages"))
            .bearer_auth(&token)
            .header("origin", "https://example.com")
            .send()
            .await
            .unwrap();
        assert_eq!(browser.status(), 403);
        // reqwest would resolve these dots before sending: write the
        // request line as a raw client could.
        for path in ["/v1/%2e%2e/admin", "/v1/..;/admin", "/v1/%2E%2e/admin"] {
            assert_eq!(raw_status(&base, path, &token).await, 404, "{path}");
        }
        assert!(!gateway.end("muster-ax-guess"));
        assert!(gateway.end(&token));
        assert!(!gateway.end(&token));
        let ended = client
            .post(format!("{base}/v1/messages"))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert_eq!(ended.status(), 401);
        assert!(seen.try_recv().is_err(), "nothing reached the API");
    }

    #[tokio::test]
    async fn a_full_gateway_ends_the_session_used_least_recently() {
        let (endpoint, _seen) = upstream().await;
        let gateway = Gateway::default();
        let open = || async {
            gateway
                .open(Upstream {
                    endpoint: endpoint.clone(),
                    auth: Auth::ApiKey,
                    key: "owner-secret".into(),
                })
                .await
                .unwrap()
        };
        let (base, first, _) = open().await;
        let mut others = Vec::new();
        for _ in 1..MAX_SESSIONS {
            others.push(open().await.1);
        }
        // The first session is in use; the second has not been used since
        // it opened.
        let used = plain()
            .post(format!("{base}/v1/messages"))
            .header("x-api-key", &first)
            .body("{}")
            .send()
            .await
            .unwrap();
        assert_eq!(used.status(), 200);
        open().await;
        assert!(gateway.end(&first), "the session in use survived");
        assert!(!gateway.end(&others[0]), "the idle one made room");
    }
}
