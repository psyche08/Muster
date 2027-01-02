//! The actual musterd handler with only a disposable PTY and test identity.
use super::*;
use app::terminal_history_action::Action;
use muster_core::SoftSigner;
use musterd::{Daemon, DaemonConfig, DefaultPlatform, MusterHandler};
use v1::{request::Req, response::Resp};

struct TerminalOnly {
    daemon: MusterHandler,
    other: Fixture,
    writes: Arc<std::sync::Mutex<Vec<u8>>>,
}

impl Handler for TerminalOnly {
    fn call(&self, ctx: Context, request: Req, sink: EventSink) -> HandlerFuture<'_> {
        if let Req::TerminalInput(input) = &request {
            self.writes.lock().unwrap().extend_from_slice(&input.bytes);
        }
        // The normal desktop bootstrap also checks voice credentials. Never
        // consult host integrations outside the terminal under test.
        match request {
            Req::TerminalSessions(_)
            | Req::TerminalCreate(_)
            | Req::TerminalAttach(_)
            | Req::TerminalHistory(_)
            | Req::TerminalInput(_)
            | Req::TerminalResize(_)
            | Req::TerminalClose(_) => self.daemon.call(ctx, request, sink),
            _ => self.other.call(ctx, request, sink),
        }
    }
}

#[test]
fn musterd_pty_scrollback_through_desktop_socket() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("terminal.sock");
    let writes = Arc::new(std::sync::Mutex::new(Vec::new()));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap();
    let daemon = runtime.block_on(async {
        let mut config = DaemonConfig::new(temp.path());
        config.name = "Workshop".into();
        config.bind = "127.0.0.1:0".parse().unwrap();
        config.allow_loopback = true;
        // Keep owner startup, credentials and external integrations off.
        config.listen = false;
        config.agent = None;
        config.cloud = false;
        config.terminal = Some(muster_terminal::TerminalKind::Pty(
            muster_terminal::pty::PtyConfig {
                shell: "/bin/cat".into(),
                cols: 80,
                rows: 8,
                ..Default::default()
            },
        ));
        let daemon = Daemon::start_with(
            config,
            Arc::new(DefaultPlatform),
            Some(Arc::new(SoftSigner::generate())),
        )
        .await
        .unwrap();
        let listener = tokio::net::UnixListener::bind(&path).unwrap();
        let handler = Arc::new(TerminalOnly {
            daemon: MusterHandler::new(Arc::downgrade(&daemon)),
            other: Fixture::default(),
            writes: writes.clone(),
        });
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            muster_rpc::serve(stream, Principal::Local, handler).await
        });
        daemon
    });
    let (client, rx) = Connection::connect(path, temp.path().join("viewer"))
        .unwrap_or_else(|_| panic!("private socket"));
    wait_for(&client, &rx, |v| v.self_.is_some());
    let control = client.core().backend().local();
    let Resp::TerminalSession(session) = runtime
        .block_on(control.call(Req::TerminalCreate(Default::default())))
        .unwrap()
    else {
        panic!("create PTY")
    };
    assert_eq!(session.source, "pty");
    let dispatch = |it| client.core().intent(app::Intent { it: Some(it) });
    dispatch(It::OpenTerminals(app::OpenTerminals {
        device_id: "*".into(),
    }));
    let list = wait_for(&client, &rx, |v| {
        v.terminals
            .as_ref()
            .is_some_and(|list| list.sessions.iter().any(|s| s.id == session.id))
    });
    let selected = list
        .terminals
        .unwrap()
        .sessions
        .into_iter()
        .find(|s| s.id == session.id)
        .unwrap();
    dispatch(It::OpenTerminal(app::OpenTerminal {
        device_id: selected.device_id,
        session: selected.id,
    }));
    wait_for(&client, &rx, |v| {
        v.terminal.as_ref().is_some_and(|t| t.history_token != 0)
    });
    // No shell. cat echoes fixed test lines back to the actual PTY.
    let type_text = |text: String| dispatch(It::TerminalText(app::TerminalText { text }));
    type_text(format!(
        "Checkpoint 42\r{}complete\r",
        "output\r".repeat(80)
    ));
    let live = wait_for(&client, &rx, |v| {
        v.terminal
            .as_ref()
            .is_some_and(|t| t.lines.iter().any(|l| l.text.contains("complete")))
    });
    let term = live.terminal.unwrap();
    assert!(!term.lines.iter().any(|l| l.text.contains("Checkpoint")));
    let review = |token, action: Action, query: &str| {
        dispatch(It::TerminalHistory(app::TerminalHistoryAction {
            token,
            action: action as i32,
            query: query.into(),
        }))
    };
    review(term.history_token, Action::Open, "");
    let opened = wait_for(&client, &rx, |v| {
        v.terminal
            .as_ref()
            .and_then(|t| t.history.as_ref())
            .is_some_and(|h| !h.loading)
    });
    let t = opened.terminal.unwrap();
    assert!(t.lines.is_empty() && t.history.unwrap().can_previous);
    type_text("blocked\r".into());
    review(t.history_token, Action::Search, "checkpoint");
    let result = wait_for(&client, &rx, |v| {
        v.terminal
            .as_ref()
            .and_then(|t| t.history.as_ref())
            .is_some_and(|h| h.query == "checkpoint")
    });
    let rows = result.terminal.unwrap().history.unwrap().rows;
    assert!(rows.iter().any(|r| r.text.contains("Checkpoint 42")));
    review(t.history_token, Action::Close, "");
    wait_for(&client, &rx, |v| {
        v.terminal
            .as_ref()
            .is_some_and(|t| t.history.is_none() && t.can_paste)
    });
    type_text("resumed\r".into());
    wait_for(&client, &rx, |v| {
        v.terminal
            .as_ref()
            .is_some_and(|t| t.lines.iter().any(|l| l.text.contains("resumed")))
    });
    // cat writes these fixed controls to the slave. Check the actual grid,
    // RPC projection and bytes reaching the daemon, including the reset.
    use app::terminal_paste_action::{Decision, Edit};
    let modes = |on| {
        wait_for(&client, &rx, |v| {
            v.terminal.as_ref().is_some_and(|t| {
                t.input_modes
                    .is_some_and(|m| m.application_cursor_keys == on && m.bracketed_paste == on)
            })
        })
        .terminal
        .unwrap()
    };
    let paste = |token, edit| {
        dispatch(It::TerminalPasteAction(app::TerminalPasteAction {
            token,
            edit: Some(edit),
        }))
    };
    type_text("\x1b[?1;2004h\r".into());
    let enabled = modes(true);
    writes.lock().unwrap().clear();
    // A completed composition is ordinary UTF-8 even in bracketed mode.
    // A pending callback from before history opened must never be replayed.
    let commit = |token, text: &str| {
        dispatch(It::TerminalCommit(app::TerminalCommit {
            token,
            text: text.into(),
        }))
    };
    assert_ne!(enabled.history_token, term.history_token);
    commit(term.history_token, "stale");
    commit(enabled.history_token, "输入🙂e\u{301}");
    dispatch(It::TerminalKey(app::TerminalKey {
        key: "enter".into(),
    }));
    wait_for(&client, &rx, |v| {
        v.terminal
            .as_ref()
            .is_some_and(|t| t.lines.iter().any(|l| l.text.contains("输入🙂e\u{301}")))
    });
    assert_eq!(*writes.lock().unwrap(), "输入🙂e\u{301}\r".as_bytes());
    writes.lock().unwrap().clear();
    paste(enabled.history_token, Edit::Prepare("one\r\ntwo\n".into()));
    let preview = wait_for(&client, &rx, |v| {
        v.terminal
            .as_ref()
            .is_some_and(|t| t.paste_review.is_some())
    })
    .terminal
    .unwrap()
    .paste_review
    .unwrap();
    assert!(preview.bracketed_paste && preview.trailing_return);
    assert!(writes.lock().unwrap().is_empty());
    paste(
        preview.token,
        Edit::Decide(Decision::OmitTrailingReturns as i32),
    );
    paste(preview.token, Edit::Decide(Decision::Paste as i32));
    dispatch(It::TerminalKey(app::TerminalKey { key: "up".into() }));
    type_text("\r\x1b[?1;2004l\r".into());
    modes(false);
    dispatch(It::TerminalKey(app::TerminalKey { key: "up".into() }));
    type_text("finished\r".into());
    wait_for(&client, &rx, |v| {
        v.terminal
            .as_ref()
            .is_some_and(|t| t.lines.iter().any(|l| l.text.contains("finished")))
    });
    assert_eq!(
        *writes.lock().unwrap(),
        b"\x1b[200~one\rtwo\x1b[201~\x1bOA\r\x1b[?1;2004l\r\x1b[Afinished\r"
    );
    // Negotiate mouse mode through the real VT parser, then check exactly
    // what reached the PTY, including ordering with ordinary text.
    use app::terminal_mouse_action::{Button, Kind};
    writes.lock().unwrap().clear();
    type_text("\x1b[?1002;1006h\r".into());
    let mode = wait_for(&client, &rx, |v| {
        v.terminal
            .as_ref()
            .and_then(|t| t.mouse)
            .is_some_and(|m| m.sending && m.drag)
    })
    .terminal
    .unwrap()
    .mouse
    .unwrap();
    let mouse = |kind: Kind, button: Button, column, steps| {
        dispatch(It::TerminalMouse(app::TerminalMouseAction {
            token: mode.token,
            kind: kind as i32,
            button: button as i32,
            column,
            row: 2,
            steps,
            ..Default::default()
        }))
    };
    mouse(Kind::Press, Button::Left, 1, 0);
    mouse(Kind::Move, Button::Left, 3, 0);
    mouse(Kind::Release, Button::Left, 3, 0);
    mouse(Kind::WheelDown, Button::None, 3, 2);
    type_text("\r\x1b[?1002;1006l\r".into());
    wait_for(&client, &rx, |v| {
        v.terminal.as_ref().is_some_and(|t| t.mouse.is_none())
    });
    mouse(Kind::Press, Button::Left, 1, 0);
    type_text("mouse-done\r".into());
    wait_for(&client, &rx, |v| {
        v.terminal
            .as_ref()
            .is_some_and(|t| t.lines.iter().any(|l| l.text.contains("mouse-done")))
    });
    assert_eq!(
        *writes.lock().unwrap(),
        b"\x1b[?1002;1006h\r\x1b[<0;2;3M\x1b[<32;4;3M\x1b[<0;4;3m\x1b[<65;4;3M\x1b[<65;4;3M\r\x1b[?1002;1006l\rmouse-done\r"
    );
    runtime.block_on(async {
        let Resp::TerminalLines(all) = control
            .call(Req::TerminalHistory(v1::TerminalHistoryRequest {
                session: session.id.clone(),
                lines: 500,
            }))
            .await
            .unwrap()
        else {
            panic!("read PTY")
        };
        control
            .call(Req::TerminalClose(v1::TerminalCloseRequest {
                session: session.id,
            }))
            .await
            .unwrap();
        assert!(!all.lines.iter().any(|l| l.text.contains("blocked")));
        daemon.shutdown().await;
    });
}
