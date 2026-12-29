//! Explicitly launched by the owner. No daemon or remote command registration.
use bytes::Bytes;
use clap::{Parser, ValueEnum};
use http_body_util::{BodyExt, Full, Limited, StreamBody, combinators::UnsyncBoxBody};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Frame, Incoming},
    header,
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::{
    convert::Infallible,
    io::{self, IsTerminal, Read},
    net::Ipv4Addr,
    path::PathBuf,
    sync::Arc,
    time::Duration,
};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::Semaphore, time::timeout};

mod upstream;

const MAX_BODY: usize = 32 * 1024 * 1024;
type Body = UnsyncBoxBody<Bytes, io::Error>;

#[derive(Clone, Copy, ValueEnum)]
enum Protocol {
    Chat,
    Messages,
    Responses,
}

impl Protocol {
    fn path(self) -> &'static str {
        match self {
            Self::Chat => "/v1/chat/completions",
            Self::Messages => "/v1/messages",
            Self::Responses => "/v1/responses",
        }
    }
}

#[derive(Parser)]
#[command(
    about = "Serve one owner-approved model at 127.0.0.1. Supply a private 64-hex-digit bridge key on stdin."
)]
struct Options {
    #[arg(long)]
    model: String,
    #[arg(long, value_enum)]
    protocol: Protocol,
    /// Absolute path of a trusted executable. No arguments or shell.
    #[arg(long)]
    helper: PathBuf,
    /// With a fixed HTTPS URL, the helper supplies a bearer token only.
    /// Otherwise it consumes and returns a native model request and response.
    #[arg(long)]
    endpoint: Option<String>,
    #[arg(long, default_value_t = 0)]
    port: u16,
}

struct Bridge {
    options: Options,
    authorization: String,
    remote: Option<upstream::Remote>,
}

fn json_reply(value: Value) -> Response<Body> {
    Response::builder()
        .header(header::CONTENT_TYPE, "application/json")
        .body(
            Full::new(Bytes::from(value.to_string()))
                .map_err(|e| match e {})
                .boxed_unsync(),
        )
        .unwrap()
}

fn error(code: StatusCode) -> Response<Body> {
    let mut reply = json_reply(json!({"error":{"message":"Provider request failed"}}));
    *reply.status_mut() = code;
    reply
}

impl Bridge {
    fn new(options: Options, key: &str) -> Result<Self, &'static str> {
        if key.len() != 64 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
            return Err("Supply a 32-byte random key as hexadecimal on stdin");
        }
        if !options.helper.is_absolute()
            || !options.helper.is_file()
            || options.model.is_empty()
            || options.model.len() > 256
            || options.model.contains(char::is_control)
        {
            return Err("Invalid helper path or model");
        }
        // Windows executes batch files through a shell.
        #[cfg(windows)]
        if !options
            .helper
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
        {
            return Err("Choose a native executable");
        }
        let remote = options
            .endpoint
            .as_deref()
            .map(upstream::Remote::new)
            .transpose()?;
        Ok(Self {
            options,
            authorization: format!("Bearer {key}"),
            remote,
        })
    }

    async fn handle(
        &self,
        req: Request<Incoming>,
        host: &str,
    ) -> Result<Response<Body>, StatusCode> {
        let headers = req.headers();
        if headers.contains_key(header::ORIGIN)
            || headers.get(header::HOST).map(|h| h.as_bytes()) != Some(host.as_bytes())
            || req.uri().authority().is_some()
            || req.uri().query().is_some()
        {
            return Err(StatusCode::FORBIDDEN);
        }
        let mut auth = headers.get_all(header::AUTHORIZATION).iter();
        if !auth
            .next()
            .is_some_and(|v| bool::from(v.as_bytes().ct_eq(self.authorization.as_bytes())))
            || auth.next().is_some()
        {
            return Err(StatusCode::UNAUTHORIZED);
        }
        let path = req
            .uri()
            .path()
            .strip_prefix("/muster-provider")
            .ok_or(StatusCode::NOT_FOUND)?;
        if req.method() == Method::GET && path == "/v1/models" {
            return Ok(json_reply(
                json!({"object":"list","data":[{"id":self.options.model,"object":"model"}]}),
            ));
        }
        if req.method() != Method::POST || path != self.options.protocol.path() {
            return Err(StatusCode::NOT_FOUND);
        }
        let raw = Limited::new(req.into_body(), MAX_BODY)
            .collect()
            .await
            .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?
            .to_bytes();
        let body: Value = serde_json::from_slice(&raw).map_err(|_| StatusCode::BAD_REQUEST)?;
        if body["model"].as_str() != Some(&self.options.model)
            || body.get("stream").is_some_and(|s| !s.is_boolean())
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        let stream = body["stream"] == true;
        // Serialize the parsed object so duplicate model keys cannot be interpreted differently.
        let mut source = self.invoke(body.to_string(), stream).await?;
        if !stream {
            let mut data = Vec::new();
            while let Some(chunk) = source
                .chunk()
                .await
                .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?
            {
                data.extend_from_slice(&chunk);
            }
            let doc: Value =
                serde_json::from_slice(&data).map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?;
            if !doc.is_object() || doc.get("error").is_some_and(|v| !v.is_null()) {
                return Err(StatusCode::UNPROCESSABLE_ENTITY);
            }
            return Ok(json_reply(doc));
        }
        // Wait for the first bytes before committing a streaming 200.
        let first = source
            .chunk()
            .await
            .map_err(|_| StatusCode::UNPROCESSABLE_ENTITY)?
            .ok_or(StatusCode::UNPROCESSABLE_ENTITY)?;
        let frames = async_stream::try_stream! {
            yield Frame::data(first);
            while let Some(chunk)=source.chunk().await? {
                yield Frame::data(chunk);
            }
        };
        Ok(Response::builder()
            .header(header::CONTENT_TYPE, "text/event-stream")
            .body(StreamBody::new(frames).boxed_unsync())
            .unwrap())
    }
}

#[tokio::main]
async fn main() -> Result<(), &'static str> {
    let options = Options::parse();
    let mut key = String::new();
    if io::stdin().is_terminal() {
        return Err("Redirect a private bridge key to stdin");
    }
    io::stdin()
        .take(67)
        .read_to_string(&mut key)
        .map_err(|_| "Cannot read key")?;
    let bridge = Arc::new(Bridge::new(options, key.trim_end_matches(['\r', '\n']))?);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, bridge.options.port))
        .await
        .map_err(|_| "Cannot bind loopback")?;
    let addr = listener.local_addr().map_err(|_| "Missing local address")?;
    eprintln!("Provider listening on http://{addr}/muster-provider");
    serve(listener, bridge)
        .await
        .map_err(|_| "Listener stopped")
}

async fn serve(listener: TcpListener, bridge: Arc<Bridge>) -> io::Result<()> {
    let host = listener.local_addr()?.to_string();
    let capacity = Arc::new(Semaphore::new(8));
    loop {
        let permit = capacity.clone().acquire_owned().await.unwrap();
        let (socket, _) = listener.accept().await?;
        let bridge = bridge.clone();
        let host = host.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let service = service_fn(move |req| {
                let bridge = bridge.clone();
                let host = host.clone();
                async move { Ok::<_, Infallible>(bridge.handle(req, &host).await.unwrap_or_else(error)) }
            });
            let connection = http1::Builder::new()
                .timer(hyper_util::rt::TokioTimer::new())
                .header_read_timeout(Duration::from_secs(10))
                .keep_alive(false)
                .serve_connection(TokioIo::new(socket), service);
            let _ = timeout(Duration::from_secs(300), connection).await;
        });
    }
}

#[cfg(test)]
mod tests;
