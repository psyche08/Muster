//! Terminals: iTerm2 / Ghostty / PTY sessions on a device and in-app SSH.
//! A locked Mac shows a Ghostty terminal only inside a Locked Use terminal
//! session, which this phone keeps open while the terminal is shown.

use super::*;
use crate::daemon_text::Shown;
use muster_i18n::{k, t};

pub(super) fn open_terminals(state: &mut State, ctx: &Ctx) {
    state.terminal_creation = None;
    let filter = if state.terminals.device_id.is_empty() {
        "*".to_string()
    } else {
        state.terminals.device_id.clone()
    };
    state.go(Screen::Terminals);
    let devices: Vec<_> = state
        .reachable_service_devices()
        .into_iter()
        .filter(|m| filter == "*" || m.device_id == filter)
        .collect();
    state.terminals_epoch += 1;
    let epoch = state.terminals_epoch;
    state.terminals_pending = devices.len();
    state.terminals = app::TerminalsView {
        device_id: filter.clone(),
        sessions: Vec::new(),
        ssh_available: filter != "*" && state.embedded && !state.is_self(&filter),
        loading: !devices.is_empty(),
        errors: Vec::new(),
        can_create: false,
        sources: Vec::new(),
        // Projected by `render`, never stored: the permission observation is
        // the daemon's, not this view's.
        authorization: None,
    };
    for member in devices {
        let device = member.device_id;
        let name = member.name;
        let self_id = if member.is_self {
            device.clone()
        } else {
            state.self_id.clone()
        };
        let backend = ctx.backend.clone();
        spawn(ctx, async move {
            let result = tokio::time::timeout(Duration::from_secs(3), async {
                let client = backend.client_for(&device, &self_id).await?;
                match unary(
                    &client,
                    Req::TerminalSessions(v1::TerminalSessionsRequest { watch: false }),
                )
                .await?
                {
                    Resp::TerminalSessions(mut list) => {
                        for session in &mut list.sessions {
                            session.device_id = device.clone();
                            session.device_name = name.clone();
                        }
                        Ok(list)
                    }
                    _ => Err(unexpected()),
                }
            })
            .await
            .unwrap_or_else(|_| {
                Err(Error::Unavailable(
                    t!(terminals::CONNECTION_TIMED_OUT).into(),
                ))
            })
            .map_err(|error| Error::Unavailable(format!("{name}: {error}").into()));
            Msg::Terminals {
                epoch,
                device,
                result,
            }
        });
    }
}

pub(super) fn open_terminal(state: &mut State, ctx: &Ctx, session: String) {
    state.detach_session_terminal();
    let device = state.target();
    let (watch, token) = state.new_watch();
    let meta = state
        .terminals
        .sessions
        .iter()
        .find(|s| s.id == session && (s.device_id.is_empty() || s.device_id == device))
        .cloned();
    state.terminal = Some(Terminal {
        device: device.clone(),
        session: session.clone(),
        kind: TerminalKind::Remote {
            _attach: Some(watch),
            lease: None,
            leased: false,
            input: Default::default(),
        },
        source: meta
            .as_ref()
            .map(|m| m.source.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "iterm2".into()),
        cols: meta.as_ref().map(|m| m.cols).unwrap_or(80),
        rows: meta.as_ref().map(|m| m.rows).unwrap_or(24),
        lines: Vec::new(),
        cursor: (0, 0),
        ended: false,
        status: t!(terminals::ATTACHING),
        rev: 0,
        desktop_attach_command: String::new(),
        iterm2_attach_command: String::new(),
        native_sources: Vec::new(),
        theme: None,
        cursor_hidden: false,
        history: Default::default(),
    });
    state.go(Screen::Terminal);
    attach(state, ctx, device, session, token);
}

/// Streams `session`'s frames until `token` ends it. A locked Mac that shows
/// this terminal only when unlocked (Ghostty) answers LockedUseRequired:
/// the terminal then asks for a Locked Use session.
fn attach(state: &State, ctx: &Ctx, device: String, session: String, token: CancellationToken) {
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    let tx = ctx.tx.clone();
    tokio::spawn(async move {
        let outcome: Result<(), muster_rpc::Error> = async {
            let client = backend
                .client_for(&device, &self_id)
                .await
                .map_err(|e| muster_rpc::Error::Io(e.to_string()))?;
            let mut call = client
                .start(Req::TerminalAttach(v1::TerminalAttachRequest {
                    session: session.clone(),
                    since_rev: 0,
                }))
                .await?;
            loop {
                tokio::select! {
                    _ = token.cancelled() => { call.cancel().await; return Ok(()); }
                    ev = call.events.recv() => match ev {
                        Some(v1::event::Ev::TerminalFrame(frame)) => {
                            let _ = tx.send(loop_message(Msg::TerminalFrame { device: device.clone(), session: session.clone(), frame }));
                        }
                        Some(_) => {}
                        None => break,
                    }
                }
            }
            call.finish().await?;
            Ok(())
        }
        .await;
        if token.is_cancelled() {
            return;
        }
        let message = match outcome {
            Err(muster_rpc::Error::Remote {
                code: v1::error::Code::LockedUseRequired,
                ..
            }) => Msg::TerminalLocked { device, session },
            outcome => Msg::WatchEnded {
                what: "terminal",
                device,
                session,
                error: outcome.err().map(|e| Error::from(e).to_string()),
            },
        };
        let _ = tx.send(loop_message(message));
    });
}

/// How often an open terminal session is renewed. Each signed window lasts
/// 15 s, so a missed renewal still leaves time for the next.
const LEASE_RENEWAL: std::time::Duration = std::time::Duration::from_secs(8);

/// The locked Mac shows this terminal only when unlocked: open a Locked Use
/// terminal session (the phone's device key signs, no prompt), then attach
/// again. The session lives while this terminal is shown and renewed every
/// few seconds; leaving the terminal, the background or an error ends it.
pub(super) fn msg_terminal_locked(state: &mut State, ctx: &Ctx, device: String, session: String) {
    let phone = state.embedded
        && state
            .self_info
            .as_ref()
            .is_some_and(|info| info.kind == "phone");
    let foreground = state.foreground;
    let network = state.network.as_ref().map(|n| n.network_id.clone());
    let op_id = state.op_id();
    let (watch, token) = state.new_watch();
    let Some(terminal) = state
        .terminal
        .as_mut()
        .filter(|t| t.device == device && t.session == session)
    else {
        return;
    };
    let TerminalKind::Remote { lease, leased, .. } = &mut terminal.kind else {
        return;
    };
    let refused = if !phone {
        Some(t!(terminals::LOCKED_OPEN_FROM_PHONE))
    } else if !foreground {
        Some(t!(terminals::MAC_LOCKED))
    } else if *leased {
        Some(t!(terminals::LEASE_NOT_KEPT))
    } else {
        None
    };
    if let Some(why) = refused {
        terminal.ended = true;
        terminal.status = why;
        return;
    }
    *leased = true;
    *lease = Some(watch);
    terminal.status = t!(terminals::UNLOCKING_UNDER_COVER);
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    let tx = ctx.tx.clone();
    tokio::spawn(async move {
        let mut nonce = None;
        let result: Result<(), Error> = async {
            let client = backend.client_for(&device, &self_id).await?;
            let signer = backend
                .signer()
                .ok_or_else(|| Error::Unavailable(t!(terminals::SIGNING_KEY_UNAVAILABLE).into()))?;
            let network: [u8; 32] = hex::decode(network.ok_or_else(unexpected)?)
                .map_err(|_| unexpected())?
                .try_into()
                .map_err(|_| unexpected())?;
            let target = muster_core::DeviceId::from_hex(&device).map_err(|_| unexpected())?;
            let requester = muster_core::DeviceId::from_hex(&self_id).map_err(|_| unexpected())?;
            let operation = muster_proto::locked_use::terminal(&op_id, &session);
            let digest = muster_proto::locked_use::digest(&operation);
            // Rust checks every challenge, first or renewal, against this
            // network, Mac, phone, session and operation before signing.
            let sign = |bytes: &[u8]| -> Result<Vec<u8>, Error> {
                let c = muster_core::locked_use::Challenge::decode(bytes)
                    .map_err(|e| Error::Invalid(e.to_string().into()))?;
                let message = c
                    .signing_message_for(&network, target, requester, &op_id, &digest)
                    .map_err(|e| Error::Invalid(e.to_string().into()))?;
                signer
                    .sign(&message)
                    .map_err(|e| Error::Unauthorized(e.to_string().into()))
            };
            let Resp::LockedUseChallenge(first) = unary(
                &client,
                Req::LockedUsePrepare(v1::LockedUsePrepareRequest {
                    operation: Some(operation.clone()),
                }),
            )
            .await?
            else {
                return Err(unexpected());
            };
            nonce = Some(
                muster_core::locked_use::Challenge::decode(&first.challenge)
                    .map_err(|e| Error::Invalid(e.to_string().into()))?
                    .nonce()
                    .to_vec(),
            );
            let signature = sign(&first.challenge)?;
            let opened = tokio::select! {
                _ = token.cancelled() => return Ok(()),
                opened = unary(&client, Req::LockedUseExecute(v1::LockedUseExecuteRequest {
                    challenge: first.challenge,
                    signature,
                })) => opened?,
            };
            match opened {
                Resp::OpResult(r) if r.status == v1::op_result::Status::Applied as i32 => {}
                Resp::OpResult(r) => return Err(Error::Unavailable(r.message.into())),
                _ => return Err(unexpected()),
            }
            let _ = tx.send(loop_message(Msg::TerminalLeaseOpened {
                device: device.clone(),
                session: session.clone(),
            }));
            loop {
                tokio::select! {
                    _ = token.cancelled() => return Ok(()),
                    _ = tokio::time::sleep(LEASE_RENEWAL) => {}
                }
                let Resp::LockedUseChallenge(next) = unary(
                    &client,
                    Req::LockedUseRenew(v1::LockedUseRenewRequest {
                        nonce: nonce.clone().unwrap_or_default(),
                    }),
                )
                .await?
                else {
                    return Err(unexpected());
                };
                let signature = sign(&next.challenge)?;
                unary(
                    &client,
                    Req::LockedUseExtend(v1::LockedUseExtendRequest {
                        challenge: next.challenge,
                        signature,
                    }),
                )
                .await?;
            }
        }
        .await;
        // Relock now rather than when the signed window runs out.
        if let Some(nonce) = nonce
            && let Ok(client) = backend.client_for(&device, &self_id).await
        {
            let reason = if token.is_cancelled() {
                "user"
            } else {
                "expired"
            };
            let _ = tokio::time::timeout(
                std::time::Duration::from_secs(3),
                unary(
                    &client,
                    Req::LockedUseCancel(v1::LockedUseCancelRequest {
                        nonce,
                        reason: reason.into(),
                    }),
                ),
            )
            .await;
        }
        if let Err(error) = result
            && !token.is_cancelled()
        {
            let _ = tx.send(loop_message(Msg::TerminalLeaseEnded {
                device,
                session,
                error: error.to_string(),
            }));
        }
    });
}

pub(super) fn msg_terminal_lease_opened(
    state: &mut State,
    ctx: &Ctx,
    device: String,
    session: String,
) {
    let (watch, token) = state.new_watch();
    let Some(terminal) = state
        .terminal
        .as_mut()
        .filter(|t| t.device == device && t.session == session)
    else {
        return;
    };
    let TerminalKind::Remote { _attach, .. } = &mut terminal.kind else {
        return;
    };
    *_attach = Some(watch);
    terminal.ended = false;
    terminal.status = t!(terminals::KEPT_UNLOCKED);
    attach(state, ctx, device, session, token);
}

pub(super) fn msg_terminal_lease_ended(
    state: &mut State,
    device: String,
    session: String,
    error: String,
) {
    if let Some(terminal) = state
        .terminal
        .as_mut()
        .filter(|t| t.device == device && t.session == session)
    {
        if let TerminalKind::Remote { lease, .. } = &mut terminal.kind {
            *lease = None;
        }
        terminal.ended = true;
        terminal.status = t!(terminals::LOCKED_AGAIN, error = error);
    }
}

/// The background ends a terminal session at once (the phone cannot keep
/// renewing it); the foreground opens the terminal again, and with it a new
/// session.
pub(super) fn background_terminal(state: &mut State) {
    state.terminal_creation = None;
    if let Some(terminal) = state.terminal.as_mut()
        && let TerminalKind::Remote { input, _attach, .. } = &mut terminal.kind
    {
        input.stop();
        *_attach = None;
        terminal.ended = true;
        terminal.status = t!(terminals::DETACHED_IN_BACKGROUND);
    }
    if let Some(terminal) = state.terminal.as_mut()
        && let TerminalKind::Remote { lease, leased, .. } = &mut terminal.kind
        && lease.take().is_some()
    {
        *leased = false;
        terminal.ended = true;
        terminal.status = t!(terminals::LOCKED_IN_BACKGROUND);
    }
}

pub(super) fn foreground_terminal(state: &mut State, ctx: &Ctx) {
    if state.screen == Screen::Chat && state.session_terminal.active {
        session_terminal_action(state, ctx, app::SessionTerminalAction { action: 0 });
        return;
    }
    if state.screen == Screen::Terminal
        && let Some(terminal) = &state.terminal
        && terminal.ended
        && matches!(terminal.kind, TerminalKind::Remote { .. })
    {
        let session = terminal.session.clone();
        state.selected = terminal.device.clone();
        open_terminal(state, ctx, session);
    }
}

pub(super) fn terminal_input(state: &mut State, ctx: &Ctx, bytes: Vec<u8>) {
    if !state.foreground
        || (state.screen != Screen::Terminal
            && !(state.screen == Screen::Chat
                && state.session_terminal.active
                && !state.session_terminal.busy))
    {
        return;
    }
    let Some(terminal) = &mut state.terminal else {
        return;
    };
    if terminal.ended || terminal.history.open() || bytes.is_empty() {
        return;
    }
    match &mut terminal.kind {
        TerminalKind::Ssh { input, .. } => {
            let _ = input.send(SshCommand::Write(bytes));
        }
        TerminalKind::Remote { input, .. } => {
            if input.stopped {
                return;
            }
            if bytes.len() > muster_terminal::MAX_PASTE.saturating_sub(input.pending.len()) {
                input.stop();
                terminal.status = t!(terminals::INPUT_BUFFER_FULL_STATUS);
                state.toast(t!(terminals::INPUT_BUFFER_FULL), true);
                return;
            }
            input.pending.extend(bytes);
            dispatch_terminal_input(state, ctx);
        }
    }
}

/// Called only by the reducer, before spawning I/O: intent order is byte order.
fn dispatch_terminal_input(state: &mut State, ctx: &Ctx) {
    let Some(terminal) = state.terminal.as_ref() else {
        return;
    };
    let TerminalKind::Remote { input, .. } = &terminal.kind else {
        return;
    };
    if terminal.ended || input.stopped || input.in_flight.is_some() || input.pending.is_empty() {
        return;
    }
    let op_id = state.op_id();
    let terminal = state.terminal.as_mut().unwrap();
    let TerminalKind::Remote { input, .. } = &mut terminal.kind else {
        return;
    };
    input.in_flight = Some(op_id.clone());
    let request = v1::TerminalInputRequest {
        op_id: op_id.clone(),
        session: terminal.session.clone(),
        bytes: std::mem::take(&mut input.pending),
    };
    let device = terminal.device.clone();
    let origin = Some((terminal.session.clone(), op_id));
    op_request_from(
        state,
        ctx,
        "input",
        device,
        Req::TerminalInput(request),
        origin,
    );
}

pub(super) fn msg_terminal_input_done(
    state: &mut State,
    ctx: &Ctx,
    device: String,
    origin: Option<(String, String)>,
    result: Result<v1::OpResult, Error>,
) {
    let Some((session, op_id)) = origin else {
        return;
    };
    let Some(terminal) = state
        .terminal
        .as_mut()
        .filter(|t| t.device == device && t.session == session)
    else {
        return;
    };
    let TerminalKind::Remote { input, .. } = &mut terminal.kind else {
        return;
    };
    if input.in_flight.as_deref() != Some(&op_id) || input.stopped {
        return;
    }
    input.in_flight = None;
    if matches!(&result, Ok(r) if matches!(v1::op_result::Status::try_from(r.status),
        Ok(v1::op_result::Status::Applied | v1::op_result::Status::Duplicate)))
    {
        dispatch_terminal_input(state, ctx);
    } else {
        let why = match result {
            Ok(r) => r.message,
            Err(e) => e.to_string(),
        };
        input.stop();
        terminal.status = t!(terminals::INPUT_STOPPED, why = why);
        state.toast(t!(terminals::INPUT_NOT_CONFIRMED), true);
    }
}

/// Trust on first use, remembered in the embedded daemon's store.
pub(super) struct Tofu {
    expected: Option<String>,
}

impl ssh::HostVerifier for Tofu {
    fn accept(&self, _key_type: &str, fingerprint: &str) -> bool {
        self.expected.as_deref().is_none_or(|e| e == fingerprint)
    }
}

pub(super) fn open_ssh(state: &mut State, ctx: &Ctx, o: app::OpenSsh) {
    state.detach_session_terminal();
    let device = state.target();
    if !state.embedded || state.is_self(&device) {
        state.toast(t!(terminals::SSH_PHONE_ONLY), true);
        return;
    }
    let port = if o.port == 0 { 22 } else { o.port as u16 };
    let cols = o.cols.clamp(2, 500) as u16;
    let rows = o.rows.clamp(1, 300) as u16;
    let user = if o.user.is_empty() {
        state
            .self_info
            .as_ref()
            .map(|i| i.name.clone())
            .unwrap_or_default()
    } else {
        o.user
    };
    let session = format!("ssh:{}:{port}", &device[..8.min(device.len())]);
    let (input_tx, mut input_rx) = mpsc::unbounded_channel::<SshCommand>();
    let (watch, token) = state.new_watch();
    let grid = Box::new(Grid::new(cols, rows));
    state.terminal = Some(Terminal {
        device: device.clone(),
        session: session.clone(),
        kind: TerminalKind::Ssh {
            grid,
            input: input_tx,
            _reader: Some(watch),
        },
        source: "ssh".into(),
        cols: cols as u32,
        rows: rows as u32,
        lines: Vec::new(),
        cursor: (0, 0),
        ended: false,
        status: t!(terminals::CONNECTING),
        rev: 0,
        desktop_attach_command: String::new(),
        iterm2_attach_command: String::new(),
        native_sources: Vec::new(),
        theme: None,
        cursor_hidden: false,
        history: Default::default(),
    });
    state.go(Screen::Terminal);
    let backend = ctx.backend.clone();
    let tx = ctx.tx.clone();
    let Some(signer) = backend.signer() else {
        state.toast(t!(terminals::SSH_NO_DEVICE_KEY), true);
        return;
    };
    let store_key = format!("ssh.host.{device}:{port}");
    let expected = backend
        .daemon()
        .and_then(|d| d.store().kv_get(&store_key).ok().flatten())
        .map(|v| String::from_utf8_lossy(&v).into_owned());
    tokio::spawn(async move {
        let outcome: Result<(), Error> = async {
            let deadline = tokio::time::Instant::now() + muster_net::reconnect::CONNECT_TIMEOUT;
            let stream = backend.forward(&device, port).await?;
            let config = ssh::SshConfig {
                user,
                cols,
                rows,
                ..ssh::SshConfig::default()
            };
            let first_time = expected.is_none();
            let verifier = Arc::new(Tofu { expected });
            let mut ssh = tokio::time::timeout_at(deadline, ssh::connect(stream, &config, signer, verifier))
                .await
                .map_err(|_| Error::Unavailable(t!(terminals::SSH_TIMED_OUT).into()))?
                .map_err(|e| Error::Unavailable(e.to_string().into()))?;
            if first_time && let Some(daemon) = backend.daemon() {
                let _ = daemon.store().kv_set(&store_key, ssh.host_fingerprint.as_bytes());
            }
            let _ = tx.send(loop_message(Msg::SshConnected {
                session: session.clone(),
                key_type: ssh.host_key_type.clone(),
                fingerprint: ssh.host_fingerprint.clone(),
            }));
            loop {
                tokio::select! {
                    _ = token.cancelled() => { ssh.close().await; return Ok(()); }
                    cmd = input_rx.recv() => match cmd {
                        Some(SshCommand::Write(bytes)) => ssh.write(&bytes).await.map_err(|e| Error::Unavailable(e.to_string().into()))?,
                        Some(SshCommand::Resize(c, r)) => ssh.resize(c, r).await.map_err(|e| Error::Unavailable(e.to_string().into()))?,
                        Some(SshCommand::Close) | None => { ssh.close().await; return Ok(()); }
                    },
                    ev = ssh.next() => match ev {
                        Some(ssh::SshEvent::Output(bytes)) => { let _ = tx.send(loop_message(Msg::SshOutput { session: session.clone(), bytes })); }
                        Some(ssh::SshEvent::Exit(code)) => { let _ = tx.send(loop_message(Msg::SshEnded { session: session.clone(), status: t!(terminals::SSH_EXITED, code = code) })); }
                        Some(ssh::SshEvent::Closed) | None => { let _ = tx.send(loop_message(Msg::SshEnded { session: session.clone(), status: t!(terminals::SSH_CLOSED) })); return Ok(()); }
                    }
                }
            }
        }
        .await;
        if let Err(error) = outcome {
            let _ = tx.send(loop_message(Msg::SshEnded {
                session,
                status: error.to_string(),
            }));
        }
    });
}

pub(super) fn apply_frame(terminal: &mut Terminal, frame: v1::TerminalFrame) {
    if frame.full {
        terminal.history.attached();
        terminal.desktop_attach_command = frame.desktop_attach_command;
        terminal.iterm2_attach_command = frame.iterm2_attach_command;
        terminal.native_sources = frame.native_sources;
        if frame.theme.is_some() {
            terminal.theme = frame.theme;
        }
        terminal.lines = frame.lines;
        terminal.lines.sort_by_key(|l| l.index);
    } else {
        for line in frame.lines {
            match terminal
                .lines
                .binary_search_by_key(&line.index, |l| l.index)
            {
                Ok(i) => terminal.lines[i] = line,
                Err(i) => terminal.lines.insert(i, line),
            }
        }
    }
    if frame.cols > 0 {
        terminal.cols = frame.cols;
    }
    if frame.rows > 0 {
        terminal.rows = frame.rows;
        terminal.lines.retain(|l| l.index < frame.rows);
    }
    terminal.cursor = (frame.cursor_x, frame.cursor_y);
    if !frame.ended {
        terminal.cursor_hidden = frame.cursor_hidden;
    }
    terminal.rev = frame.rev;
    if frame.ended {
        terminal.ended = true;
        terminal.status = t!(terminals::ENDED);
    }
}

pub(super) fn intent_open_terminals(state: &mut State, ctx: &Ctx, r: app::OpenTerminals) {
    let filter = if r.device_id.is_empty() {
        if state.terminals.device_id.is_empty() {
            "*".into()
        } else {
            state.terminals.device_id.clone()
        }
    } else {
        r.device_id
    };
    if filter != "*"
        && !state
            .service_devices()
            .iter()
            .any(|m| m.device_id == filter)
    {
        state.toast(t!(terminals::CHOOSE_DEVICE), true);
        return;
    }
    state.terminals.device_id = filter.clone();
    if filter != "*" {
        state.selected = filter;
    }
    open_terminals(state, ctx);
}

pub(super) fn intent_open_terminal(state: &mut State, ctx: &Ctx, o: app::OpenTerminal) {
    if !o.device_id.is_empty() {
        if !state
            .terminals
            .sessions
            .iter()
            .any(|s| s.id == o.session && s.device_id == o.device_id)
        {
            state.toast(t!(terminals::NO_LONGER_LISTED), true);
            return;
        }
        state.selected = o.device_id;
    }
    open_terminal(state, ctx, o.session);
}

/// Clipboard text as input (`muster_terminal::paste_bytes`). Bracketed when
/// the program asked for it: known for our SSH grid; iTerm2 and remote PTY
/// sessions do not report the mode, so their pastes are plain.
pub(super) fn intent_terminal_paste(state: &mut State, ctx: &Ctx, p: app::TerminalPaste) {
    let Some(terminal) = &state.terminal else {
        return;
    };
    if p.text.len() > muster_terminal::MAX_PASTE {
        state.toast(
            t!(
                terminals::PASTE_TOO_LARGE,
                size_kb = p.text.len().div_ceil(1024),
                limit_kb = muster_terminal::MAX_PASTE / 1024
            ),
            true,
        );
        return;
    }
    let bracketed =
        matches!(&terminal.kind, TerminalKind::Ssh { grid, .. } if grid.bracketed_paste);
    terminal_input(state, ctx, muster_terminal::paste_bytes(&p.text, bracketed));
}

pub(super) fn intent_terminal_key(state: &mut State, ctx: &Ctx, k: app::TerminalKey) {
    if let Some(bytes) = muster_terminal::key_bytes(&k.key) {
        terminal_input(state, ctx, bytes);
    }
}

// A combined-directory source key is local to this view. Never forward the
// device prefix, and never accept an arbitrary device from a platform intent.
pub(super) fn creation_target(state: &State, source: &str) -> Option<(String, String)> {
    let filter = &state.terminals.device_id;
    if !state.terminals.sources.iter().any(|s| s.source == source) {
        return None;
    }
    let (device, source) = if filter == "*" {
        source.split_once('/')?
    } else {
        (filter.as_str(), source)
    };
    if source.is_empty()
        || state.offline(device)
        || (!state.is_self(device)
            && !state
                .reachable_service_devices()
                .iter()
                .any(|m| m.device_id == device))
    {
        return None;
    }
    Some((device.into(), source.into()))
}

pub(super) fn intent_terminal_create(state: &mut State, ctx: &Ctx, mut c: app::TerminalCreate) {
    if state.terminal_creation.is_some() {
        return;
    }
    // Native attachment stays with the current terminal's device, even if
    // the global selected device changed while its conversation remained open.
    let (device, managed_session) = if c.attach_managed {
        let Some(terminal) = state
            .terminal
            .as_ref()
            .filter(|t| t.source == "tmux" && !t.ended)
        else {
            return;
        };
        if !terminal.native_sources.iter().any(|s| s.source == c.source) {
            return;
        }
        (terminal.device.clone(), terminal.session.clone())
    } else {
        let Some((device, source)) = creation_target(state, &c.source) else {
            state.toast(t!(terminals::SELECT_DEVICE_TO_CREATE), true);
            return;
        };
        c.source = source;
        (device, String::new())
    };
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    let network = state.network.as_ref().map(|n| n.network_id.clone());
    let phone = state.embedded
        && state.foreground
        && state.self_info.as_ref().is_some_and(|i| i.kind == "phone");
    let op_id = state.op_id();
    let (watch, token) = state.new_watch();
    state.terminal_creation = Some((op_id.clone(), watch));
    state.busy += 1;
    spawn(ctx, async move {
        let request = v1::TerminalCreateRequest {
            profile: c.profile,
            background: false,
            source: c.source,
            managed_session,
            op_id: op_id.clone(),
        };
        let result =
            create_terminal_request(backend, &device, &self_id, network, phone, request, token)
                .await;
        Msg::TerminalCreated {
            device,
            op_id,
            attach_managed: c.attach_managed,
            result,
        }
    });
}

/// A one-shot creation proof never grants access to the resulting terminal.
/// Its normal attach opens a separate session-bound lease after relock.
#[allow(clippy::too_many_arguments)]
async fn create_terminal_request(
    backend: Arc<crate::backend::Backend>,
    device: &str,
    self_id: &str,
    network: Option<String>,
    phone: bool,
    request: v1::TerminalCreateRequest,
    token: CancellationToken,
) -> Result<v1::TerminalSession, Error> {
    let client = tokio::select! {
        biased;
        _ = token.cancelled() => return Err(Error::Unavailable(t!(terminals::CREATION_CANCELLED).into())),
        client = backend.client_for(device, self_id) => client?,
    };
    let mut nonce = None;
    let work = async {
        if matches!(request.source.as_str(), "ghostty" | "ghostty/tab" | "") {
            let Resp::DeviceInfo(info) =
                unary(&client, Req::DeviceInfo(v1::DeviceInfoRequest {})).await?
            else {
                return Err(unexpected());
            };
            if !info
                .services
                .iter()
                .any(|s| s == "terminal.create.locked.v1")
            {
                return Err(Error::Unavailable(t!(terminals::UPDATE_FOR_GHOSTTY).into()));
            }
        }
        let response = match client.call(Req::TerminalCreate(request.clone())).await {
            Err(muster_rpc::Error::Remote {
                code: v1::error::Code::LockedUseRequired,
                ..
            }) => {
                if !phone {
                    return Err(Error::Unavailable(t!(terminals::GHOSTTY_FROM_PHONE).into()));
                }
                let operation =
                    muster_proto::locked_use::operation(&Req::TerminalCreate(request.clone()))
                        .ok_or_else(unexpected)?;
                let Resp::LockedUseChallenge(first) = unary(
                    &client,
                    Req::LockedUsePrepare(v1::LockedUsePrepareRequest {
                        operation: Some(operation.clone()),
                    }),
                )
                .await?
                else {
                    return Err(unexpected());
                };
                let challenge = muster_core::locked_use::Challenge::decode(&first.challenge)
                    .map_err(|e| Error::Invalid(e.to_string().into()))?;
                nonce = Some(challenge.nonce().to_vec());
                let network: [u8; 32] = hex::decode(network.ok_or_else(unexpected)?)
                    .map_err(|_| unexpected())?
                    .try_into()
                    .map_err(|_| unexpected())?;
                let target = muster_core::DeviceId::from_hex(device).map_err(|_| unexpected())?;
                let requester =
                    muster_core::DeviceId::from_hex(self_id).map_err(|_| unexpected())?;
                let message = challenge
                    .signing_message_for(
                        &network,
                        target,
                        requester,
                        &request.op_id,
                        &muster_proto::locked_use::digest(&operation),
                    )
                    .map_err(|e| Error::Invalid(e.to_string().into()))?;
                let signer = backend.signer().ok_or_else(|| {
                    Error::Unavailable(t!(terminals::SIGNING_KEY_UNAVAILABLE).into())
                })?;
                let signature = signer
                    .sign(&message)
                    .map_err(|e| Error::Unauthorized(e.to_string().into()))?;
                unary(
                    &client,
                    Req::LockedUseExecute(v1::LockedUseExecuteRequest {
                        challenge: first.challenge,
                        signature,
                    }),
                )
                .await?
            }
            result => result?,
        };
        match response {
            Resp::TerminalSession(mut session) => {
                session.device_id = device.into();
                Ok(session)
            }
            Resp::OpResult(result) => Err(Error::Unavailable(result.message.into())),
            _ => Err(unexpected()),
        }
    };
    let result = tokio::select! {
        biased;
        _ = token.cancelled() => Err(Error::Unavailable(t!(terminals::CREATION_CANCELLED_INSPECT).into())),
        result = work => result,
    };
    if let Some(nonce) = nonce {
        let _ = tokio::time::timeout(
            Duration::from_secs(3),
            unary(
                &client,
                Req::LockedUseCancel(v1::LockedUseCancelRequest {
                    nonce,
                    ..Default::default()
                }),
            ),
        )
        .await;
    }
    result
}

pub(super) fn intent_terminal_resize(state: &mut State, ctx: &Ctx, r: app::TerminalResize) {
    let Some(terminal) = &mut state.terminal else {
        return;
    };
    if terminal.history.open() || !terminal.resizable() {
        // Somebody's iTerm2 window: the shell fits the grid it is
        // given; its viewport never reaches the device.
        return;
    }
    let (cols, rows) = (r.cols.clamp(2, 500), r.rows.clamp(1, 300));
    terminal.cols = cols;
    terminal.rows = rows;
    match &mut terminal.kind {
        TerminalKind::Ssh { grid, input, .. } => {
            grid.resize(cols as u16, rows as u16);
            let _ = input.send(SshCommand::Resize(cols as u16, rows as u16));
            let frame = grid.full_frame(&terminal.session);
            apply_frame(terminal, frame);
        }
        TerminalKind::Remote { .. } => {
            let (device, session) = (terminal.device.clone(), terminal.session.clone());
            let self_id = state.self_id.clone();
            let backend = ctx.backend.clone();
            spawn(ctx, async move {
                let result = async {
                    let client = backend.client_for(&device, &self_id).await?;
                    unary(
                        &client,
                        Req::TerminalResize(v1::TerminalResizeRequest {
                            session,
                            cols,
                            rows,
                        }),
                    )
                    .await?;
                    Ok(None)
                }
                .await;
                Msg::Done {
                    what: "resize",
                    result,
                }
            });
        }
    }
}

pub(super) fn intent_close_terminal(state: &mut State) {
    if let Some(terminal) = state.terminal.take()
        && let TerminalKind::Ssh { input, .. } = &terminal.kind
    {
        let _ = input.send(SshCommand::Close);
    }
    if state.screen == Screen::Terminal {
        state.back();
    }
}

pub(super) fn msg_terminals(
    state: &mut State,
    epoch: u64,
    device: String,
    result: Result<v1::TerminalSessionList, Error>,
) {
    if state.terminals_epoch != epoch
        || (state.terminals.device_id != "*" && state.terminals.device_id != device)
    {
        return;
    }
    state.terminals_pending = state.terminals_pending.saturating_sub(1);
    state.terminals.loading = state.terminals_pending > 0;
    let combined = state.terminals.device_id == "*";
    let prefix = format!("{device}/");
    state
        .terminals
        .sources
        .retain(|s| combined && !s.source.starts_with(&prefix));
    state.terminals.can_create = !state.terminals.sources.is_empty();
    // A late answer from a member that has gone offline since.
    if state.offline(&device) {
        return;
    }
    match result {
        Ok(list) => {
            let name = state
                .service_devices()
                .into_iter()
                .find(|m| m.device_id == device)
                .map(|m| m.name)
                .filter(|name| !name.is_empty())
                .unwrap_or_else(|| device.clone());
            for mut item in list
                .sources
                .iter()
                .filter(|s| !s.source.is_empty())
                .cloned()
            {
                let app = match item.source.as_str() {
                    "iterm2" | "iterm2/tab" => Some("iTerm2"),
                    "ghostty" | "ghostty/tab" => Some("Ghostty"),
                    _ => None,
                };
                if let Some(app) = app {
                    if item.source.ends_with("/tab") {
                        item.label = t!(terminals::NEW_TAB, app = app);
                    } else if list
                        .sources
                        .iter()
                        .any(|s| s.source == format!("{}/tab", item.source))
                    {
                        item.label = t!(terminals::NEW_WINDOW, app = app);
                    }
                }
                if combined {
                    item.source = format!("{prefix}{}", item.source);
                    item.label = format!("{name} · {}", item.label);
                }
                state.terminals.sources.push(item);
            }
            if combined {
                state
                    .terminals
                    .sources
                    .sort_by(|a, b| (&a.label, &a.source).cmp(&(&b.label, &b.source)));
            }
            state.terminals.can_create = !state.terminals.sources.is_empty();
            state.terminals.errors.extend(list.errors);
            state.terminals.sessions.retain(|s| s.device_id != device);
            state.terminals.sessions.extend(list.sessions);
            state.terminals.sessions.sort_by(|a, b| {
                (&a.device_name, &a.title, &a.id).cmp(&(&b.device_name, &b.title, &b.id))
            });
        }
        Err(error) => state.terminals.errors.push(error.to_string()),
    }
}

pub(super) fn msg_terminal_created(
    state: &mut State,
    ctx: &Ctx,
    device: String,
    op_id: String,
    attach_managed: bool,
    result: Result<v1::TerminalSession, Error>,
) {
    state.busy = state.busy.saturating_sub(1);
    if state.terminal_creation.as_ref().map(|(id, _)| id) != Some(&op_id) {
        return;
    }
    state.terminal_creation = None;
    match result {
        Ok(_) if attach_managed => {}
        Ok(session) => {
            state.terminals.sessions.push(session.clone());
            state.selected = if state.is_self(&device) {
                String::new()
            } else {
                device
            };
            open_terminal(state, ctx, session.id);
        }
        Err(error) => state.toast(format!("new terminal: {error}"), true),
    }
}

pub(super) fn msg_terminal_frame(
    state: &mut State,
    device: String,
    session: String,
    frame: v1::TerminalFrame,
) {
    if let Some(terminal) = &mut state.terminal
        && terminal.device == device
        && terminal.session == session
    {
        if terminal.status == muster_i18n::text(k::terminals::ATTACHING) {
            terminal.status = t!(terminals::ATTACHED);
        }
        apply_frame(terminal, frame);
    }
}

pub(super) fn msg_ssh_connected(
    state: &mut State,
    session: String,
    key_type: String,
    fingerprint: String,
) {
    if let Some(terminal) = &mut state.terminal
        && terminal.session == session
    {
        terminal.status = t!(
            terminals::SSH_CONNECTED,
            key_type = key_type,
            fingerprint = fingerprint
        );
    }
}

pub(super) fn msg_ssh_output(state: &mut State, session: String, bytes: Vec<u8>) {
    if let Some(terminal) = &mut state.terminal
        && terminal.session == session
        && let TerminalKind::Ssh { grid, input, .. } = &mut terminal.kind
    {
        let replies = grid.feed(&bytes);
        if !replies.is_empty() {
            let _ = input.send(SshCommand::Write(replies));
        }
        if let Some(frame) = grid.frame(&session) {
            apply_frame(terminal, frame);
        }
    }
}

pub(super) fn msg_ssh_ended(state: &mut State, session: String, status: String) {
    if let Some(terminal) = &mut state.terminal
        && terminal.session == session
    {
        terminal.ended = true;
        terminal.status = status;
    }
}

/// Leaving a content tab detaches the stream, never kills the tmux shell.
pub(super) fn detach_session_terminal(state: &mut State) {
    state.detach_session_terminal();
}

pub(super) fn session_terminal_action(
    state: &mut State,
    ctx: &Ctx,
    action: app::SessionTerminalAction,
) {
    if action.action == 3 {
        detach_session_terminal(state);
        return;
    }
    if state.screen != Screen::Chat
        || state.session_terminal.busy
        || !(0..=2).contains(&action.action)
    {
        return;
    }
    let Some(chat) = &state.chat else {
        return;
    };
    if (action.action != 1 && chat.session.cwd.is_empty()) || chat.session.mode == "chat" {
        state.session_terminal.error = t!(terminals::NO_WORKING_DIRECTORY);
        return;
    }
    let (device, agent) = (chat.device.clone(), chat.session.id.clone());
    // Terminal actions never retarget a global selected-device value.
    let self_id = state.self_id.clone();
    let op_id = state.op_id();
    state.session_terminal.epoch += 1;
    let epoch = state.session_terminal.epoch;
    state.session_terminal.busy = true;
    state.session_terminal.error.clear();
    let backend = ctx.backend.clone();
    spawn(ctx, async move {
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            let response = unary(
                &client,
                Req::AgentTerminal(v1::AgentTerminalRequest {
                    session: agent.clone(),
                    op_id,
                    action: action.action,
                }),
            )
            .await?;
            match response {
                Resp::OpResult(r) if matches!(r.status, 0 | 1) => Ok(r.result_id),
                Resp::OpResult(r) => Err(Error::Unavailable(r.message.into())),
                _ => Err(unexpected()),
            }
        }
        .await;
        Msg::SessionTerminalReady {
            epoch,
            device,
            agent,
            result,
        }
    });
}

pub(super) fn session_terminal_ready(
    state: &mut State,
    ctx: &Ctx,
    epoch: u64,
    device: String,
    agent: String,
    result: Result<String, Error>,
) {
    if epoch != state.session_terminal.epoch
        || state.screen != Screen::Chat
        || state.chat_target() != Some((device.clone(), agent))
    {
        return;
    }
    state.session_terminal.busy = false;
    match result {
        Err(error) => state.session_terminal.error = error.shown(),
        Ok(session) if session.is_empty() => {
            state.terminal = None;
            state.session_terminal.active = false;
        }
        Ok(session) => {
            let (watch, token) = state.new_watch();
            state.terminal = Some(Terminal {
                device: device.clone(),
                session: session.clone(),
                kind: TerminalKind::Remote {
                    _attach: Some(watch),
                    lease: None,
                    leased: false,
                    input: Default::default(),
                },
                source: "tmux".into(),
                cols: 80,
                rows: 24,
                lines: Vec::new(),
                cursor: (0, 0),
                ended: false,
                status: t!(terminals::ATTACHING),
                rev: 0,
                desktop_attach_command: String::new(),
                iterm2_attach_command: String::new(),
                native_sources: Vec::new(),
                theme: None,
                cursor_hidden: false,
                history: Default::default(),
            });
            state.session_terminal.active = true;
            attach(state, ctx, device, session, token);
        }
    }
}
