use super::{Bridge, MAX_BODY, Protocol};
use bytes::Bytes;
use hyper::{StatusCode, header};
use reqwest::{Client, Url};
use std::{io, process::Stdio, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::{Child, ChildStdout, Command},
    time::timeout,
};

pub(super) struct Remote {
    url: Url,
    client: Client,
}

impl Remote {
    pub(super) fn new(endpoint: &str) -> Result<Self, &'static str> {
        let url = Url::parse(endpoint).map_err(|_| "Invalid endpoint")?;
        if url.scheme() != "https"
            || !url.username().is_empty()
            || url.password().is_some()
            || url.query().is_some()
            || url.fragment().is_some()
            || url.host().is_none()
        {
            return Err("Use a fixed HTTPS endpoint without credentials, query or fragment");
        }
        let client = Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(290))
            .build()
            .map_err(|_| "Cannot initialize transport")?;
        Ok(Self { url, client })
    }
}

enum Source {
    Process(Child, ChildStdout),
    Network(reqwest::Response),
}

pub(super) struct Output {
    source: Source,
    remaining: usize,
}

impl Output {
    pub(super) async fn chunk(&mut self) -> io::Result<Option<Bytes>> {
        let fail = || io::Error::other("Provider interrupted");
        let bytes = match &mut self.source {
            Source::Network(r) => r.chunk().await.map_err(|_| fail())?,
            Source::Process(child, stdout) => {
                let mut buf = vec![0; 16384];
                let n = stdout.read(&mut buf).await?;
                if n == 0 {
                    if !child.wait().await?.success() {
                        return Err(fail());
                    }
                    None
                } else {
                    buf.truncate(n);
                    Some(Bytes::from(buf))
                }
            }
        };
        if let Some(b) = &bytes {
            self.remaining = self.remaining.checked_sub(b.len()).ok_or_else(fail)?;
        }
        Ok(bytes)
    }
}

fn bearer(raw: &[u8]) -> Result<&str, StatusCode> {
    let token = std::str::from_utf8(raw)
        .map_err(|_| StatusCode::UNAUTHORIZED)?
        .trim_end_matches(['\r', '\n']);
    if token.is_empty()
        || raw.len() > 8192
        || !token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-._~+/=".contains(&b))
    {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(token)
}

impl Bridge {
    pub(super) async fn invoke(&self, body: String, stream: bool) -> Result<Output, StatusCode> {
        let mut command = Command::new(&self.options.helper);
        command
            .kill_on_drop(true)
            .env_clear()
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        for name in [
            "HOME",
            "PATH",
            "USER",
            "LANG",
            "TMPDIR",
            "SystemRoot",
            "USERPROFILE",
            "APPDATA",
            "LOCALAPPDATA",
            "TEMP",
            "TMP",
            "XDG_RUNTIME_DIR",
            "XDG_CONFIG_HOME",
        ] {
            if let Some(value) = std::env::var_os(name) {
                command.env(name, value);
            }
        }
        let source = if let Some(remote) = &self.remote {
            // The credential process sees neither model input nor bridge authentication.
            let mut child = command
                .stdin(Stdio::null())
                .spawn()
                .map_err(|_| StatusCode::UNAUTHORIZED)?;
            let mut raw = Vec::new();
            let read = async {
                child
                    .stdout
                    .take()
                    .unwrap()
                    .take(8193)
                    .read_to_end(&mut raw)
                    .await
                    .ok()?;
                if raw.len() > 8192 {
                    return None;
                }
                child.wait().await.ok()?.success().then_some(())
            };
            timeout(Duration::from_secs(30), read)
                .await
                .ok()
                .flatten()
                .ok_or(StatusCode::UNAUTHORIZED)?;
            let mut req = remote
                .client
                .post(remote.url.clone())
                .bearer_auth(bearer(&raw)?)
                .header(header::CONTENT_TYPE, "application/json")
                .header(
                    header::ACCEPT,
                    if stream {
                        "text/event-stream"
                    } else {
                        "application/json"
                    },
                );
            if matches!(self.options.protocol, Protocol::Messages) {
                req = req.header("anthropic-version", "2023-06-01");
            }
            let response = req
                .body(body)
                .send()
                .await
                .map_err(|_| StatusCode::BAD_GATEWAY)?;
            match response.status().as_u16() {
                200 => {}
                400..=599 => return Err(response.status()),
                _ => return Err(StatusCode::UNPROCESSABLE_ENTITY),
            }
            if stream
                && !response
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|t| {
                        t.split(';')
                            .next()
                            .unwrap_or_default()
                            .trim()
                            .eq_ignore_ascii_case("text/event-stream")
                    })
            {
                return Err(StatusCode::UNPROCESSABLE_ENTITY);
            }
            Source::Network(response)
        } else {
            let failed = StatusCode::UNPROCESSABLE_ENTITY;
            let mut child = command.stdin(Stdio::piped()).spawn().map_err(|_| failed)?;
            let mut input = child.stdin.take().unwrap();
            input.write_all(body.as_bytes()).await.map_err(|_| failed)?;
            drop(input);
            let output = child.stdout.take().unwrap();
            Source::Process(child, output)
        };
        Ok(Output {
            source,
            remaining: MAX_BODY,
        })
    }
}

#[cfg(all(test, unix))]
impl Remote {
    pub(super) fn trust_fixture(&mut self, cert: reqwest::Certificate) {
        self.client = Client::builder()
            .https_only(true)
            .no_proxy()
            .add_root_certificate(cert)
            .build()
            .unwrap();
    }
}
