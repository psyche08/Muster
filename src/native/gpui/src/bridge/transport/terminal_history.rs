//! The actual musterd handler with only a disposable PTY and test identity.
use super::*;
use app::terminal_history_action::Action;
use muster_core::SoftSigner;
use musterd::{Daemon, DaemonConfig, DefaultPlatform, MusterHandler};
use v1::{request::Req, response::Resp};

struct TerminalOnly {
    daemon: MusterHandler,
    other: Fixture,
}

impl Handler for TerminalOnly {
    fn call(&self, ctx: Context, request: Req, sink: EventSink) -> HandlerFuture<'_> {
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
