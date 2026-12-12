//! The iTerm2 API client (ARCHITECTURE §3.6.3): WebSocket over iTerm2's
//! private Unix socket, protobuf messages, screen-update notifications,
//! and per-line deltas computed here so the wire carries only what changed.
//! Proven by the P0 itermrs POC; this is the same code with a service face.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

#[cfg(unix)]
use futures_util::{SinkExt, StreamExt};
use prost::Message as _;
#[cfg(unix)]
use tokio::net::UnixStream;
use tokio::sync::{broadcast, mpsc, oneshot, watch};
#[cfg(unix)]
use tokio_tungstenite::tungstenite::Message;
#[cfg(unix)]
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
#[cfg(unix)]
use tokio_tungstenite::tungstenite::http::HeaderValue;

use crate::grid::is_wide;
use crate::proto::client_originated_message::Submessage as Req;
use crate::proto::server_originated_message::Submessage as Resp;
use crate::proto::{
    ClientOriginatedMessage, GetBufferRequest, LineRange, ListSessionsRequest,
    ListSessionsResponse, Notification, NotificationRequest, NotificationType, SendTextRequest,
    ServerOriginatedMessage, SessionSummary, SplitTreeNode,
    split_tree_node::split_tree_link::Child,
};
use crate::{
    Capture, CapturedLine, Error, StyledRow, TerminalFrame, TerminalLine, TerminalSession,
};
use muster_proto::v1::TerminalTheme;

pub const SUBPROTOCOL: &str = "api.iterm2.com";
pub const LIBRARY_VERSION: &str = "rust 0.1";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Screen updates within this window collapse into one fetch.
const COALESCE: Duration = Duration::from_millis(16);

#[cfg(all(test, unix))]
#[path = "iterm2_tests.rs"]
mod simulation_tests;

#[derive(Clone, Debug)]
pub struct Cookie {
    pub cookie: String,
    pub key: String,
}

impl Cookie {
    fn parse(raw: &str) -> Result<Self, Error> {
        let mut parts = raw.split_whitespace();
        match (parts.next(), parts.next()) {
            (Some(cookie), Some(key)) => Ok(Self {
                cookie: cookie.to_string(),
                key: key.to_string(),
            }),
            _ => Err(Error::Unavailable(
                "iTerm2 returned an incomplete cookie/key pair".into(),
            )),
        }
    }

    /// From the environment iTerm2 sets in its own shells (useful for tests).
    pub fn from_env() -> Option<Self> {
        Some(Self {
            cookie: std::env::var("ITERM2_COOKIE").ok()?,
            key: std::env::var("ITERM2_KEY").ok()?,
        })
    }

    /// Through Apple Events, which needs the Automation grant (decision D6).
    /// The in-process NSAppleScript shim replaces this once muster-platform
    /// carries it; `osascript` attributes to the same responsible process.
    pub async fn request(app: &str, name: &str) -> Result<Self, Error> {
        let target = if app == "iTerm2" {
            r#"application id "com.googlecode.iterm2""#.to_owned()
        } else {
            format!(
                "application \"{}\"",
                app.replace('\\', "\\\\").replace('"', "\\\"")
            )
        };
        let script = format!(
            "on run argv\ntell {target} to request cookie and key for app named (item 1 of argv)\nend run"
        );
        let output = tokio::time::timeout(
            REQUEST_TIMEOUT,
            tokio::process::Command::new("/usr/bin/osascript")
                .args(["-e", &script, "--", name])
                .kill_on_drop(true)
                .output(),
        )
        .await
        .map_err(|_| {
            Error::Unavailable(
                "iTerm2 cookie request timed out; check local Automation setup".into(),
            )
        })?
        .map_err(|e| Error::Unavailable(format!("osascript: {e}")))?;
        if !output.status.success() {
            return Err(Error::Unavailable(format!(
                "iTerm2 cookie request failed: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Self::parse(String::from_utf8_lossy(&output.stdout).trim())
    }
}

pub fn default_socket() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    home.join("Library/Application Support/iTerm2/private/socket")
}

// No lock is held across an await. A synchronous guard also lets cancellation
// remove its waiter immediately, including while the outbound queue is full.
type Pending = Arc<std::sync::Mutex<HashMap<i64, oneshot::Sender<ServerOriginatedMessage>>>>;

struct PendingRequest<'a> {
    pending: &'a Pending,
    id: i64,
}

impl Drop for PendingRequest<'_> {
    fn drop(&mut self) {
        self.pending.lock().unwrap().remove(&self.id);
    }
}

/// One connection to iTerm2.
pub struct Iterm2 {
    outbound: mpsc::Sender<Vec<u8>>,
    closed: watch::Receiver<bool>,
    pending: Pending,
    next_id: AtomicI64,
    notifications: broadcast::Sender<Arc<Notification>>,
}

impl Iterm2 {
    #[cfg(not(unix))]
    pub async fn connect(_: &Path, _: &Cookie, _: &str) -> Result<Arc<Self>, Error> {
        Err(Error::Unavailable("iTerm2 requires macOS".into()))
    }

    #[cfg(unix)]
    pub async fn connect(
        socket: &Path,
        cookie: &Cookie,
        advisory_name: &str,
    ) -> Result<Arc<Self>, Error> {
        let stream = UnixStream::connect(socket)
            .await
            .map_err(|e| Error::Unavailable(format!("iTerm2 socket {}: {e}", socket.display())))?;
        // The handshake headers (Host, Upgrade, Sec-WebSocket-Key, ...)
        // come from tungstenite; iTerm2's are added on top.
        let mut request = "ws://localhost/"
            .into_client_request()
            .map_err(|e| Error::Protocol(e.to_string()))?;
        let headers = request.headers_mut();
        for (name, value) in [
            ("Origin", "http://localhost"),
            ("Sec-WebSocket-Protocol", SUBPROTOCOL),
            ("x-iterm2-library-version", LIBRARY_VERSION),
            ("x-iterm2-advisory-name", advisory_name),
            ("x-iterm2-disable-auth-ui", "true"),
            ("x-iterm2-cookie", cookie.cookie.as_str()),
            ("x-iterm2-key", cookie.key.as_str()),
        ] {
            headers.insert(
                name,
                HeaderValue::from_str(value).map_err(|e| Error::Protocol(e.to_string()))?,
            );
        }
        let (ws, _) = tokio_tungstenite::client_async(request, stream)
            .await
            .map_err(|e| Error::Unavailable(format!("iTerm2 refused the connection: {e}")))?;
        let (mut sink, mut source) = ws.split();
        let (outbound, mut outbound_rx) = mpsc::channel::<Vec<u8>>(64);
        let (notifications, _) = broadcast::channel(1024);
        let pending: Pending = Arc::default();
        let (close_tx, closed) = watch::channel(false);
        let writer_closed = close_tx.clone();
        let writer_pending = pending.clone();
        tokio::spawn(async move {
            while let Some(bytes) = outbound_rx.recv().await {
                if sink.send(Message::Binary(bytes.into())).await.is_err() {
                    break;
                }
            }
            let _ = writer_closed.send(true);
            writer_pending.lock().unwrap().clear();
            let _ = sink.close().await;
        });
        let reader_pending = pending.clone();
        let reader_closed = close_tx;
        let notify = notifications.clone();
        tokio::spawn(async move {
            while let Some(frame) = source.next().await {
                let bytes = match frame {
                    Ok(Message::Binary(bytes)) => bytes,
                    Ok(Message::Close(_)) | Err(_) => break,
                    Ok(_) => continue,
                };
                let Ok(message) = ServerOriginatedMessage::decode(&bytes[..]) else {
                    continue;
                };
                match (message.id, message.submessage) {
                    (_, Some(Resp::Notification(notification))) => {
                        let _ = notify.send(Arc::new(notification));
                    }
                    (Some(id), submessage) => {
                        if let Some(waiter) = reader_pending.lock().unwrap().remove(&id) {
                            let _ = waiter.send(ServerOriginatedMessage {
                                id: Some(id),
                                submessage,
                            });
                        }
                    }
                    _ => {}
                }
            }
            let _ = reader_closed.send(true);
            reader_pending.lock().unwrap().clear();
        });
        Ok(Arc::new(Self {
            outbound,
            closed,
            pending,
            next_id: AtomicI64::new(1),
            notifications,
        }))
    }

    pub fn is_closed(&self) -> bool {
        *self.closed.borrow()
    }

    pub async fn closed(&self) {
        let mut closed = self.closed.clone();
        let _ = closed.wait_for(|closed| *closed).await;
    }

    async fn request(&self, submessage: Req) -> Result<Resp, Error> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        {
            let mut pending = self.pending.lock().unwrap();
            if self.is_closed() {
                return Err(Error::Unavailable("iTerm2 connection closed".into()));
            }
            pending.insert(id, tx);
        }
        let _pending = PendingRequest {
            pending: &self.pending,
            id,
        };
        let message = ClientOriginatedMessage {
            id: Some(id),
            submessage: Some(submessage),
        };
        let exchange = async {
            self.outbound
                .send(message.encode_to_vec())
                .await
                .map_err(|_| Error::Unavailable("iTerm2 connection closed".into()))?;
            rx.await
                .map_err(|_| Error::Unavailable("iTerm2 connection closed".into()))
        };
        let reply = tokio::select! {
            // A receipt already delivered before disconnect remains valid.
            biased;
            result = tokio::time::timeout(REQUEST_TIMEOUT, exchange) =>
                result.map_err(|_| Error::Protocol(format!("iTerm2 request {id} timed out")))??,
            _ = self.closed() => return Err(Error::Unavailable("iTerm2 connection closed".into())),
        };
        match reply.submessage {
            Some(Resp::Error(text)) => Err(Error::Protocol(format!("iTerm2: {text}"))),
            Some(other) => Ok(other),
            None => Err(Error::Protocol("empty iTerm2 response".into())),
        }
    }

    pub fn subscribe_notifications(&self) -> broadcast::Receiver<Arc<Notification>> {
        self.notifications.subscribe()
    }

    pub async fn sessions(&self) -> Result<Vec<TerminalSession>, Error> {
        match self
            .request(Req::ListSessionsRequest(ListSessionsRequest {}))
            .await?
        {
            Resp::ListSessionsResponse(reply) => Ok(flatten(&reply)),
            other => Err(Error::Protocol(format!("unexpected reply {other:?}"))),
        }
    }

    pub async fn subscribe(
        &self,
        kind: NotificationType,
        session: Option<&str>,
    ) -> Result<(), Error> {
        let reply = self
            .request(Req::NotificationRequest(NotificationRequest {
                session: session.map(str::to_string),
                subscribe: Some(true),
                notification_type: Some(kind as i32),
                arguments: None,
            }))
            .await?;
        match reply {
            Resp::NotificationResponse(reply) => {
                use crate::proto::notification_response::Status;
                match reply.status() {
                    Status::Ok | Status::AlreadySubscribed => Ok(()),
                    other => Err(Error::Protocol(format!("subscribe {kind:?}: {other:?}"))),
                }
            }
            other => Err(Error::Protocol(format!("unexpected reply {other:?}"))),
        }
    }

    /// The visible screen (or the last `trailing` lines) with its colours
    /// and attributes, and the cursor.
    pub async fn buffer(
        &self,
        session: &str,
        trailing: Option<i32>,
    ) -> Result<(Vec<StyledRow>, (u32, u32)), Error> {
        let line_range = match trailing {
            Some(n) => LineRange {
                trailing_lines: Some(n),
                ..Default::default()
            },
            None => LineRange {
                screen_contents_only: Some(true),
                ..Default::default()
            },
        };
        let reply = self
            .request(Req::GetBufferRequest(GetBufferRequest {
                session: Some(session.to_string()),
                line_range: Some(line_range),
                include_styles: Some(true),
            }))
            .await?;
        let Resp::GetBufferResponse(reply) = reply else {
            return Err(Error::Protocol("unexpected GetBuffer reply".into()));
        };
        if reply.status() != crate::proto::get_buffer_response::Status::Ok {
            return Err(Error::NotFound(format!(
                "session {session}: {:?}",
                reply.status()
            )));
        }
        let (x, y) = screen_cursor(&reply);
        let lines: Vec<StyledRow> = reply.contents.into_iter().map(styled_row).collect();
        // iTerm2 counts the cursor in cells; the wire counts characters.
        let x = lines.get(y as usize).map_or(x, |row| {
            crate::char_index(row.text.chars().count(), &row.cells, x)
        });
        Ok((lines, (x, y)))
    }

    /// The session profile's colours, font and cursor (ADR 0376). Display
    /// only; a refusal or an older iTerm2 leaves the client's default.
    pub async fn theme(&self, session: &str) -> Result<TerminalTheme, Error> {
        let reply = self
            .request(Req::GetProfilePropertyRequest(
                crate::proto::GetProfilePropertyRequest {
                    session: Some(session.to_string()),
                    keys: crate::theme::ITERM2_KEYS
                        .iter()
                        .map(|k| k.to_string())
                        .collect(),
                },
            ))
            .await?;
        let Resp::GetProfilePropertyResponse(reply) = reply else {
            return Err(Error::Protocol(
                "unexpected GetProfileProperty reply".into(),
            ));
        };
        if reply.status() != crate::proto::get_profile_property_response::Status::Ok {
            return Err(Error::NotFound(format!(
                "profile of {session}: {:?}",
                reply.status()
            )));
        }
        Ok(crate::theme::from_iterm2(reply.properties.iter().map(
            |p| {
                (
                    p.key.as_deref().unwrap_or_default(),
                    p.json_value.as_deref().unwrap_or_default(),
                )
            },
        )))
    }

    /// The session's grid in cells, which the text alone cannot tell
    /// (trailing blank cells are not reported).
    pub async fn grid_size(&self, session: &str) -> Result<(u32, u32), Error> {
        let reply = self
            .request(Req::GetPropertyRequest(crate::proto::GetPropertyRequest {
                identifier: Some(crate::proto::get_property_request::Identifier::SessionId(
                    session.to_string(),
                )),
                name: Some("grid_size".into()),
            }))
            .await?;
        let Resp::GetPropertyResponse(reply) = reply else {
            return Err(Error::Protocol("unexpected GetProperty reply".into()));
        };
        let value: serde_json::Value = serde_json::from_str(reply.json_value())
            .map_err(|e| Error::Protocol(format!("grid_size: {e}")))?;
        let dimension = |name: &str| {
            value
                .get(name)
                .and_then(serde_json::Value::as_u64)
                .filter(|n| *n > 0 && *n <= 4096)
                .map(|n| n as u32)
        };
        match (dimension("width"), dimension("height")) {
            (Some(width), Some(height)) => Ok((width, height)),
            _ => Err(Error::Protocol("grid_size: missing dimensions".into())),
        }
    }

    /// Session variables (e.g. "session.jobPid", "session.tty") as JSON values.
    pub async fn variables(
        &self,
        session: &str,
        names: &[&str],
    ) -> Result<HashMap<String, serde_json::Value>, Error> {
        let reply = self
            .request(Req::VariableRequest(crate::proto::VariableRequest {
                scope: Some(crate::proto::variable_request::Scope::SessionId(
                    session.to_string(),
                )),
                set: Vec::new(),
                get: names.iter().map(|n| n.to_string()).collect(),
            }))
            .await?;
        let Resp::VariableResponse(reply) = reply else {
            return Err(Error::Protocol("unexpected Variable reply".into()));
        };
        if reply.status() != crate::proto::variable_response::Status::Ok {
            return Err(Error::NotFound(format!(
                "session {session}: {:?}",
                reply.status()
            )));
        }
        Ok(names
            .iter()
            .zip(reply.values)
            .map(|(name, value)| {
                (
                    name.to_string(),
                    serde_json::from_str(&value).unwrap_or(serde_json::Value::Null),
                )
            })
            .collect())
    }

    /// The screen with line boundaries, the cursor and the job behind the
    /// session, for the controller that types into a CLI.
    pub async fn capture(&self, session: &str) -> Result<Capture, Error> {
        let vars = self
            .variables(session, &["session.jobPid", "session.tty"])
            .await?;
        let reply = self
            .request(Req::GetBufferRequest(GetBufferRequest {
                session: Some(session.to_string()),
                line_range: Some(LineRange {
                    screen_contents_only: Some(true),
                    ..Default::default()
                }),
                include_styles: Some(false),
            }))
            .await?;
        let Resp::GetBufferResponse(reply) = reply else {
            return Err(Error::Protocol("unexpected GetBuffer reply".into()));
        };
        if reply.status() != crate::proto::get_buffer_response::Status::Ok {
            return Err(Error::NotFound(format!(
                "session {session}: {:?}",
                reply.status()
            )));
        }
        let cursor = screen_cursor(&reply);
        let lines = reply
            .contents
            .into_iter()
            .map(|l| CapturedLine {
                hard_eol: l.continuation() == crate::proto::line_contents::Continuation::HardEol,
                text: l.text.unwrap_or_default(),
            })
            .collect();
        Ok(Capture {
            lines,
            cursor: (cursor.0 as usize, cursor.1 as usize),
            job_pid: vars
                .get("session.jobPid")
                .and_then(|v| v.as_u64())
                .unwrap_or(0) as u32,
            tty: vars
                .get("session.tty")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string(),
        })
    }

    /// Sends `text` only if the screen still equals `expected` (captured
    /// again right before, broadcast suppressed). A failure after the send
    /// went out is reported as `Unavailable`; a changed screen as `Conflict`.
    pub async fn send_if_unchanged(
        &self,
        session: &str,
        expected: &Capture,
        text: &str,
    ) -> Result<(), Error> {
        let now = self.capture(session).await?;
        if now != *expected {
            return Err(Error::Conflict("the screen changed".into()));
        }
        self.send_text(session, text).await
    }

    pub async fn send_text(&self, session: &str, text: &str) -> Result<(), Error> {
        let reply = self
            .request(Req::SendTextRequest(SendTextRequest {
                session: Some(session.to_string()),
                text: Some(text.to_string()),
                suppress_broadcast: Some(true),
            }))
            .await?;
        match reply {
            Resp::SendTextResponse(reply)
                if reply.status() == crate::proto::send_text_response::Status::Ok =>
            {
                Ok(())
            }
            Resp::SendTextResponse(reply) => Err(Error::NotFound(format!(
                "session {session}: {:?}",
                reply.status()
            ))),
            other => Err(Error::Protocol(format!("unexpected reply {other:?}"))),
        }
    }

    pub async fn create_tab(
        &self,
        profile: Option<&str>,
        background: bool,
    ) -> Result<TerminalSession, Error> {
        self.create_window(profile, background, None).await
    }

    /// The command is a new profile's initial process, never input to a shell.
    pub async fn create_window(
        &self,
        profile: Option<&str>,
        background: bool,
        command: Option<&str>,
    ) -> Result<TerminalSession, Error> {
        self.create_in_window(profile, background, command, None)
            .await
    }

    pub async fn current_window_id(&self) -> Result<String, Error> {
        let Resp::FocusResponse(reply) = self
            .request(Req::FocusRequest(crate::proto::FocusRequest {}))
            .await?
        else {
            return Err(Error::Protocol("unexpected Focus reply".into()));
        };
        current_window(reply)
    }

    pub async fn create_in_window(
        &self,
        profile: Option<&str>,
        background: bool,
        command: Option<&str>,
        window_id: Option<String>,
    ) -> Result<TerminalSession, Error> {
        let mut request = create_window_request(profile, background, command);
        request.window_id = window_id.clone();
        let reply = self.request(Req::CreateTabRequest(request)).await?;
        let Resp::CreateTabResponse(reply) = reply else {
            return Err(Error::Protocol("unexpected CreateTab reply".into()));
        };
        if reply.status() != crate::proto::create_tab_response::Status::Ok {
            return Err(Error::Protocol(format!("create tab: {:?}", reply.status())));
        }
        if window_id.is_some() && reply.window_id != window_id {
            return Err(Error::Protocol("iTerm2 returned a different window".into()));
        }
        Ok(TerminalSession {
            id: reply.session_id.unwrap_or_default(),
            title: String::new(),
            cols: 0,
            rows: 0,
            window_id: reply.window_id.unwrap_or_default(),
            tab_id: reply.tab_id.map(|id| id.to_string()).unwrap_or_default(),
            source: "iterm2".into(),
            device_id: String::new(),
            device_name: String::new(),
        })
    }

    pub async fn resize(&self, session: &str, cols: u32, rows: u32) -> Result<(), Error> {
        let reply = self
            .request(Req::SetPropertyRequest(crate::proto::SetPropertyRequest {
                identifier: Some(crate::proto::set_property_request::Identifier::SessionId(
                    session.to_string(),
                )),
                name: Some("grid_size".into()),
                json_value: Some(format!("{{\"width\":{cols},\"height\":{rows}}}")),
            }))
            .await?;
        match reply {
            Resp::SetPropertyResponse(reply)
                if reply.status() == crate::proto::set_property_response::Status::Ok =>
            {
                Ok(())
            }
            Resp::SetPropertyResponse(reply) => {
                Err(Error::Protocol(format!("resize: {:?}", reply.status())))
            }
            other => Err(Error::Protocol(format!("unexpected reply {other:?}"))),
        }
    }

    pub async fn close(&self, session: &str) -> Result<(), Error> {
        let reply = self
            .request(Req::CloseRequest(crate::proto::CloseRequest {
                target: Some(crate::proto::close_request::Target::Sessions(
                    crate::proto::close_request::CloseSessions {
                        session_ids: vec![session.to_string()],
                    },
                )),
                force: Some(false),
            }))
            .await?;
        match reply {
            Resp::CloseResponse(reply)
                if reply.statuses == [crate::proto::close_response::Status::Ok as i32] =>
            {
                Ok(())
            }
            Resp::CloseResponse(reply) => Err(Error::Protocol(format!(
                "close refused or unconfirmed: {:?}",
                reply.statuses
            ))),
            other => Err(Error::Protocol(format!("unexpected reply {other:?}"))),
        }
    }

    /// Frames for one session: a full snapshot first, then only changed
    /// lines, driven by screen-update notifications coalesced over 16 ms.
    /// Ends when the session terminates or the receiver is dropped.
    pub async fn attach(
        self: &Arc<Self>,
        session: &str,
        since_rev: u64,
        frames: mpsc::Sender<TerminalFrame>,
    ) -> Result<(), Error> {
        tokio::select! {
            _ = frames.closed() => Ok(()),
            _ = self.closed() => Err(Error::Unavailable("iTerm2 connection closed".into())),
            result = self.attach_frames(session, since_rev, &frames) => result,
        }
    }

    async fn attach_frames(
        &self,
        session: &str,
        since_rev: u64,
        frames: &mpsc::Sender<TerminalFrame>,
    ) -> Result<(), Error> {
        // Subscribe locally first: updates may arrive with the server's ack.
        let mut notifications = self.subscribe_notifications();
        self.subscribe(NotificationType::NotifyOnScreenUpdate, Some(session))
            .await?;
        self.subscribe(NotificationType::NotifyOnTerminateSession, None)
            .await?;
        let mut rev = since_rev;
        // Appearance and grid width are display only: an older iTerm2 that
        // refuses them still gets a working (default-styled) view.
        let theme = self
            .theme(session)
            .await
            .inspect_err(|e| log::debug!("iTerm2 profile theme unavailable: {e}"))
            .ok();
        let grid = self.grid_size(session).await.ok();
        let (lines, cursor) = self.buffer(session, None).await?;
        rev += 1;
        let width = |lines: &[StyledRow]| {
            lines
                .iter()
                // Cells for current clients; characters for clients that
                // draw one character per column (ADR 0376).
                .map(|l| crate::row_cells(&l.text, &l.cells).max(l.text.chars().count() as u32))
                .max()
                .unwrap_or(0)
                .max(grid.map_or(0, |g| g.0))
        };
        let full = TerminalFrame {
            session: session.to_string(),
            rev,
            full: true,
            cols: width(&lines),
            rows: lines.len() as u32,
            lines: lines
                .iter()
                .enumerate()
                .map(|(i, row)| TerminalLine {
                    index: i as u32,
                    text: row.text.clone(),
                    styles: row.styles.clone(),
                    cell_widths: row.cells.clone(),
                })
                .collect(),
            cursor_x: cursor.0,
            cursor_y: cursor.1,
            ended: false,
            theme,
            ..Default::default()
        };
        let mut previous: Vec<StyledRow> = lines;
        let mut previous_cursor = cursor;
        if frames.send(full).await.is_err() {
            return Ok(());
        }
        loop {
            let next = tokio::select! {
                _ = frames.closed() => return Ok(()),
                _ = self.closed() => return Err(Error::Unavailable("iTerm2 connection closed".into())),
                next = notifications.recv() => next,
            };
            let terminated = |n: &Notification| {
                n.terminate_session_notification
                    .as_ref()
                    .is_some_and(|t| t.session_id() == session)
            };
            let mut ended = false;
            match next {
                Ok(n) if terminated(&n) => ended = true,
                Ok(n)
                    if n.screen_update_notification
                        .as_ref()
                        .is_some_and(|u| u.session() == session) => {}
                Ok(_) => continue,
                // A lost notification may be the last change; fetch a fresh
                // snapshot even if the retained notifications are unrelated.
                Err(broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => break,
            }
            if !ended {
                let deadline = tokio::time::sleep(COALESCE);
                tokio::pin!(deadline);
                loop {
                    tokio::select! {
                        _ = &mut deadline => break,
                        more = notifications.recv() => match more {
                            Ok(n) if terminated(&n) => { ended = true; break; },
                            Ok(_) | Err(broadcast::error::RecvError::Lagged(_)) => {},
                            Err(_) => break,
                        }
                    }
                }
            }
            if ended {
                let _ = frames
                    .send(TerminalFrame {
                        session: session.to_string(),
                        rev: rev + 1,
                        ended: true,
                        ..Default::default()
                    })
                    .await;
                break;
            }
            // Never silently leave an attached view displaying stale output.
            let (lines, cursor) = self.buffer(session, None).await?;
            let delta = crate::styled_line_delta(&previous, &lines);
            if delta.is_none() && previous_cursor == cursor {
                continue;
            }
            let delta = delta.unwrap_or(crate::LineDelta {
                full: false,
                lines: Vec::new(),
            });
            previous_cursor = cursor;
            previous = lines;
            rev += 1;
            let frame = TerminalFrame {
                session: session.to_string(),
                rev,
                full: delta.full,
                cols: width(&previous),
                rows: previous.len() as u32,
                lines: delta.lines,
                cursor_x: cursor.0,
                cursor_y: cursor.1,
                ended: false,
                ..Default::default()
            };
            if frames.send(frame).await.is_err() {
                break;
            }
        }
        Ok(())
    }
}

fn current_window(reply: crate::proto::FocusResponse) -> Result<String, Error> {
    use crate::proto::focus_changed_notification::Event;
    let mut windows = reply.notifications.into_iter().filter_map(|n| {
        let Event::Window(w) = n.event? else {
            return None;
        };
        match w.window_status {
            Some(0 | 1) => w.window_id.filter(|id| !id.is_empty()),
            _ => None,
        }
    });
    windows
        .next()
        .filter(|_| windows.next().is_none())
        .ok_or_else(|| Error::Unavailable("iTerm2 has no unique current window".into()))
}

fn cell_color(standard: Option<u32>, rgb: Option<&crate::proto::RgbColor>) -> crate::grid::Color {
    if let Some(index) = standard.filter(|n| *n < 256) {
        return 0x0200_0000 | index;
    }
    if let Some(c) = rgb {
        let channel = |v: Option<u32>| v.unwrap_or(0).min(255);
        return 0x0100_0000 | (channel(c.red) << 16) | (channel(c.green) << 8) | channel(c.blue);
    }
    0
}

fn cell_style(style: &crate::proto::CellStyle) -> crate::grid::Style {
    use crate::grid::*;
    use crate::proto::cell_style::{BgColor, FgColor};
    let fg = match &style.fg_color {
        Some(FgColor::FgStandard(n)) => cell_color(Some(*n), None),
        Some(FgColor::FgRgb(c)) => cell_color(None, Some(c)),
        _ => 0,
    };
    let bg = match &style.bg_color {
        Some(BgColor::BgStandard(n)) => cell_color(Some(*n), None),
        Some(BgColor::BgRgb(c)) => cell_color(None, Some(c)),
        _ => 0,
    };
    let mut flags = 0;
    for (on, flag) in [
        (style.bold(), FLAG_BOLD),
        (style.italic(), FLAG_ITALIC),
        (style.underline(), FLAG_UNDERLINE),
        (style.inverse(), FLAG_INVERSE),
        (style.faint(), FLAG_DIM),
        (style.strikethrough(), FLAG_STRIKE),
    ] {
        if on {
            flags |= flag;
        }
    }
    Style { fg, bg, flags }
}

/// One iTerm2 line as a row (ADR 0376): its characters, one style unit and
/// one cell width each, then the styles of the blank cells past the text.
/// A cell holding several code points gives the first its cell and the rest
/// none; the empty cell after a wide character is that character's right half
/// and any other empty cell is a blank. Wide means wide in the shared table or
/// followed by an emoji presentation selector: a character iTerm2 draws wide
/// that the table calls narrow keeps a blank after it, so the layout still
/// matches iTerm2's cells, while an uninitialized cell after any narrow
/// character (common between TUI borders) is never taken for a right half.
fn styled_row(line: crate::proto::LineContents) -> crate::StyledRow {
    use crate::grid::{Cell, Style, encode_styles};
    let text = line.text.unwrap_or_default();
    let cell_styles: Vec<Style> = line
        .style
        .iter()
        .flat_map(|s| std::iter::repeat_n(cell_style(s), s.repeats.unwrap_or(1).max(1) as usize))
        .collect();
    let style_at = |cell: usize| cell_styles.get(cell).copied().unwrap_or_default();
    let mut chars: Vec<Cell> = Vec::with_capacity(text.len());
    let mut widths: Vec<u8> = Vec::with_capacity(text.len());
    let mut points = text.chars();
    let mut cell = 0usize;
    if !line.code_points_per_cell.is_empty() {
        // The character whose cell came last, if it is wide.
        let mut wide_before: Option<usize> = None;
        for run in &line.code_points_per_cell {
            for _ in 0..run.repeats.unwrap_or(1).max(1) {
                let n = run.num_code_points.unwrap_or(1).max(0) as usize;
                if n == 0 {
                    match wide_before.take() {
                        Some(base) => widths[base] = 2,
                        None => {
                            chars.push(Cell::new(' ', style_at(cell)));
                            widths.push(1);
                        }
                    }
                    cell += 1;
                    continue;
                }
                let base = chars.len();
                let mut wide = false;
                for k in 0..n {
                    let Some(ch) = points.next() else { break };
                    // An emoji presentation selector makes its base wide.
                    wide |= is_wide(ch) || ch == '\u{FE0F}';
                    chars.push(Cell::new(ch, style_at(cell)));
                    widths.push(u8::from(k == 0));
                }
                wide_before = (wide && chars.len() > base).then_some(base);
                cell += 1;
            }
        }
    }
    // Text iTerm2 gave no cells for is laid out as it draws it.
    let rest: String = points.collect();
    for (ch, w) in rest.chars().zip(crate::drawn_cells(&rest)) {
        chars.push(Cell::new(ch, style_at(cell)));
        widths.push(w);
        cell += w as usize;
    }
    let row_text: String = chars.iter().map(|c| c.ch).collect();
    if widths.iter().all(|w| *w == 1) {
        widths.clear();
    }
    let blanks = cell_styles
        .iter()
        .skip(cell)
        .map(|style| Cell::new(' ', *style));
    let units: Vec<Cell> = chars.into_iter().chain(blanks).collect();
    crate::StyledRow {
        text: row_text,
        styles: encode_styles(&units),
        cells: widths,
    }
}

/// The cursor as (column, row on screen), from the absolute buffer coordinates.
fn screen_cursor(reply: &crate::proto::GetBufferResponse) -> (u32, u32) {
    let first_line = reply
        .windowed_coord_range
        .as_ref()
        .and_then(|w| w.coord_range.as_ref())
        .and_then(|r| r.start.as_ref())
        .map(|c| c.y())
        .unwrap_or(0);
    reply
        .cursor
        .as_ref()
        .map(|c| (c.x().max(0) as u32, (c.y() - first_line).max(0) as u32))
        .unwrap_or((0, 0))
}

fn walk<'a>(node: &'a SplitTreeNode, out: &mut Vec<&'a SessionSummary>) {
    for link in &node.links {
        match &link.child {
            Some(Child::Session(session)) => out.push(session),
            Some(Child::Node(inner)) => walk(inner, out),
            None => {}
        }
    }
}

fn flatten(list: &ListSessionsResponse) -> Vec<TerminalSession> {
    let mut out = Vec::new();
    for window in &list.windows {
        for tab in &window.tabs {
            let mut sessions = Vec::new();
            if let Some(root) = &tab.root {
                walk(root, &mut sessions);
            }
            for session in sessions {
                out.push(TerminalSession {
                    id: session.unique_identifier().to_string(),
                    title: session.title().to_string(),
                    cols: session
                        .grid_size
                        .as_ref()
                        .map(|s| s.width() as u32)
                        .unwrap_or(0),
                    rows: session
                        .grid_size
                        .as_ref()
                        .map(|s| s.height() as u32)
                        .unwrap_or(0),
                    window_id: window.window_id().to_string(),
                    tab_id: tab.tab_id().to_string(),
                    source: "iterm2".into(),
                    device_id: String::new(),
                    device_name: String::new(),
                });
            }
        }
    }
    out
}

fn create_window_request(
    profile: Option<&str>,
    background: bool,
    command: Option<&str>,
) -> crate::proto::CreateTabRequest {
    crate::proto::CreateTabRequest {
        profile_name: profile.map(str::to_owned),
        select_tab: Some(!background),
        custom_profile_properties: command
            .map(|command| {
                vec![
                    crate::proto::ProfileProperty {
                        key: Some("Custom Command".into()),
                        json_value: Some("\"Yes\"".into()),
                    },
                    crate::proto::ProfileProperty {
                        key: Some("Command".into()),
                        json_value: Some(
                            serde_json::to_string(command).expect("string serialization"),
                        ),
                    },
                ]
            })
            .unwrap_or_default(),
        ..Default::default()
    }
}

#[cfg(all(test, unix))]
mod creation_tests {
    #[test]
    fn only_one_live_window_can_receive_a_tab() {
        use crate::proto::{
            FocusChangedNotification, FocusResponse,
            focus_changed_notification::{Event, Window},
        };
        let focus = |statuses: &[i32]| FocusResponse {
            notifications: statuses
                .iter()
                .map(|status| FocusChangedNotification {
                    event: Some(Event::Window(Window {
                        window_status: Some(*status),
                        window_id: Some(format!("w{status}")),
                    })),
                })
                .collect(),
        };
        assert_eq!(super::current_window(focus(&[2, 1])).unwrap(), "w1");
        assert_eq!(super::current_window(focus(&[0])).unwrap(), "w0");
        for bad in [&[][..], &[2], &[0, 1]] {
            assert!(super::current_window(focus(bad)).is_err());
        }
    }

    use super::*;
    #[test]
    fn command_is_initial_profile_data_and_window_target_is_unset() {
        let command = "/bin/sh -c 'printf \"hello\\n\"'";
        let request = create_window_request(Some("Fixture profile"), false, Some(command));
        assert!(request.window_id.is_none());
        assert_eq!(request.select_tab, Some(true));
        assert_eq!(
            request.custom_profile_properties[0].json_value.as_deref(),
            Some("\"Yes\"")
        );
        let encoded = request.custom_profile_properties[1]
            .json_value
            .as_ref()
            .unwrap();
        assert_eq!(serde_json::from_str::<String>(encoded).unwrap(), command);
        assert!(
            create_window_request(None, true, None)
                .custom_profile_properties
                .is_empty()
        );
    }
}

#[cfg(all(test, unix))]
mod native_protocol_tests {
    use super::*;
    use crate::proto::*;

    #[tokio::test]
    #[allow(clippy::result_large_err)] // tungstenite fixes the handshake callback error type.
    async fn existing_sessions_and_new_windows_share_connection_without_input_rescans() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("api.sock");
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let command = "/bin/sh -c 'printf fixture'";
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut ws = tokio_tungstenite::accept_hdr_async(stream, |_: &tokio_tungstenite::tungstenite::handshake::server::Request, mut response: tokio_tungstenite::tungstenite::handshake::server::Response| {
                response.headers_mut().insert("Sec-WebSocket-Protocol", HeaderValue::from_static(SUBPROTOCOL));
                Ok(response)
            }).await.unwrap();
            let mut lists = 0;
            let mut inputs = 0;
            for _ in 0..4 {
                let Message::Binary(bytes) = ws.next().await.unwrap().unwrap() else {
                    panic!("binary request expected")
                };
                let request = ClientOriginatedMessage::decode(&bytes[..]).unwrap();
                let reply = match request.submessage.unwrap() {
                    Req::ListSessionsRequest(_) => {
                        lists += 1;
                        Resp::ListSessionsResponse(ListSessionsResponse {
                            windows: vec![list_sessions_response::Window {
                                window_id: Some("window-a".into()),
                                tabs: vec![list_sessions_response::Tab {
                                    tab_id: Some("tab-a".into()),
                                    root: Some(SplitTreeNode {
                                        links: vec![split_tree_node::SplitTreeLink {
                                            child: Some(Child::Session(SessionSummary {
                                                unique_identifier: Some("existing:opaque".into()),
                                                title: Some("fixture shell".into()),
                                                ..Default::default()
                                            })),
                                        }],
                                        ..Default::default()
                                    }),
                                    ..Default::default()
                                }],
                                ..Default::default()
                            }],
                            ..Default::default()
                        })
                    }
                    Req::SendTextRequest(r) => {
                        assert_eq!(r.session.as_deref(), Some("existing:opaque"));
                        inputs += 1;
                        Resp::SendTextResponse(SendTextResponse::default())
                    }
                    Req::CreateTabRequest(r) => {
                        assert!(r.window_id.is_none());
                        assert_eq!(
                            serde_json::from_str::<String>(
                                r.custom_profile_properties[1].json_value.as_ref().unwrap()
                            )
                            .unwrap(),
                            command
                        );
                        Resp::CreateTabResponse(CreateTabResponse {
                            session_id: Some("new-native-id".into()),
                            window_id: Some("new-window".into()),
                            ..Default::default()
                        })
                    }
                    other => panic!("unexpected request {other:?}"),
                };
                ws.send(Message::Binary(
                    ServerOriginatedMessage {
                        id: request.id,
                        submessage: Some(reply),
                    }
                    .encode_to_vec()
                    .into(),
                ))
                .await
                .unwrap();
            }
            assert_eq!((lists, inputs), (1, 2));
            ws.close(None).await.unwrap();
        });
        let client = Iterm2::connect(
            &path,
            &Cookie {
                cookie: "fixture".into(),
                key: "fixture".into(),
            },
            "fixture",
        )
        .await
        .unwrap();
        let service = crate::TerminalService {
            config: crate::TerminalConfig::default(),
            connection: tokio::sync::Mutex::new(Some(client.clone())),
        };
        assert_eq!(service.sessions().await.unwrap()[0].id, "existing:opaque");
        service.input("existing:opaque", b"a").await.unwrap();
        service.input("existing:opaque", b"b").await.unwrap();
        assert_eq!(
            service
                .create_command(None, false, command)
                .await
                .unwrap()
                .id,
            "new-native-id"
        );
        server.await.unwrap();
        tokio::time::timeout(Duration::from_secs(1), async {
            while !client.is_closed() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        assert!(
            client
                .send_text("existing:opaque", "must not replay")
                .await
                .is_err()
        );
    }
}

#[cfg(all(test, unix))]
mod disconnect_tests {
    use super::*;
    #[tokio::test]
    async fn idle_view_detaches_and_transport_loss_ends_the_stream() {
        for disconnect in [false, true] {
            let (outbound, mut requests) = mpsc::channel::<Vec<u8>>(8);
            let (close, closed) = watch::channel(false);
            let pending: Pending = Arc::default();
            let replies = pending.clone();
            let responder = tokio::spawn(async move {
                while let Some(bytes) = requests.recv().await {
                    let request = ClientOriginatedMessage::decode(&bytes[..]).unwrap();
                    let reply = match request.submessage.unwrap() {
                        Req::NotificationRequest(_) => {
                            Resp::NotificationResponse(crate::proto::NotificationResponse::default())
                        }
                        Req::GetBufferRequest(_) => {
                            Resp::GetBufferResponse(crate::proto::GetBufferResponse::default())
                        }
                        // An iTerm2 that refuses appearance requests still attaches.
                        Req::GetProfilePropertyRequest(_) | Req::GetPropertyRequest(_) => {
                            Resp::Error("unsupported".into())
                        }
                        other => panic!("unexpected request {other:?}"),
                    };
                    if let Some(tx) = replies.lock().unwrap().remove(&request.id.unwrap()) {
                        let _ = tx.send(ServerOriginatedMessage {
                            id: request.id,
                            submessage: Some(reply),
                        });
                    }
                }
            });
            let client = Arc::new(Iterm2 {
                outbound,
                closed,
                pending,
                next_id: AtomicI64::new(1),
                notifications: broadcast::channel(8).0,
            });
            let (frames, mut rx) = mpsc::channel(1);
            let attach = tokio::spawn(async move { client.attach("fixture", 0, frames).await });
            assert!(rx.recv().await.unwrap().full);
            if disconnect {
                close.send(true).unwrap();
            } else {
                drop(rx);
            }
            let result = tokio::time::timeout(Duration::from_secs(1), attach)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(result.is_err(), disconnect);
            tokio::time::timeout(Duration::from_secs(1), responder)
                .await
                .unwrap()
                .unwrap();
        }
    }
}

#[cfg(all(test, unix))]
mod row_tests {
    use super::*;
    use crate::grid::decode_styles;
    use crate::proto::{CellStyle, CodePointsPerCell, LineContents, cell_style::FgColor};

    fn cells(num_code_points: i32, repeats: i32) -> CodePointsPerCell {
        CodePointsPerCell {
            num_code_points: Some(num_code_points),
            repeats: Some(repeats),
        }
    }

    fn style(fg: Option<u32>, repeats: u32) -> CellStyle {
        CellStyle {
            fg_color: fg.map(FgColor::FgStandard),
            repeats: Some(repeats),
            ..Default::default()
        }
    }

    #[test]
    fn a_line_becomes_one_unit_per_character_with_its_cell_widths() {
        let row = styled_row(LineContents {
            text: Some("中an\u{303}".into()),
            code_points_per_cell: vec![
                cells(1, 1),
                cells(0, 1),
                cells(1, 1),
                cells(2, 1),
                cells(0, 1),
            ],
            style: vec![style(Some(1), 2), style(None, 3), style(Some(4), 1)],
            ..Default::default()
        });
        assert_eq!(
            row.text, "中an\u{303} ",
            "an empty cell after a narrow one is a blank"
        );
        assert_eq!(row.cells, vec![2, 1, 1, 0, 1]);
        let runs: Vec<(u16, u32)> = decode_styles(&row.styles)
            .iter()
            .map(|r| (r.len, r.style.fg))
            .collect();
        assert_eq!(runs, [(1, 0x0200_0001), (4, 0), (1, 0x0200_0004)]);
        assert_eq!(crate::row_cells(&row.text, &row.cells), 5);
    }
}
