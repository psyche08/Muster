//! Opt-in checks against a real WSL distribution. Never select a user's
//! existing tab by its profile or distribution name.
use super::{Client, Daemon, Duration, Req, Resp, unauthorized, v1, windows_terminal_pair};
use futures_util::FutureExt;
use muster_rpc::Call;
use std::sync::Arc;
use tokio::time::{sleep, timeout};

async fn with_pair(run: impl AsyncFnOnce(&Arc<Daemon>, &str, &Client, &str)) {
    let distro = std::env::var("MUSTER_TEST_WSL_DISTRO")
        .expect("set MUSTER_TEST_WSL_DISTRO to an initialized test distribution");
    // wt treats a semicolon even inside quotes as another launch command.
    assert!(
        !distro.is_empty() && !distro.starts_with('-') && !distro.contains([';', '"', '\r', '\n'])
    );
    let root = tempfile::tempdir().unwrap();
    let (host, phone, remote, pending) = windows_terminal_pair(root.path()).await;

    // A live ConPTY reader blocks runtime shutdown. Even on assertion failure,
    // close only the disposable daemon's PTYs, never the native tab inventory.
    let result = std::panic::AssertUnwindSafe(timeout(
        Duration::from_secs(75),
        run(&host, &pending.device_id, &remote, &distro),
    ))
    .catch_unwind()
    .await;
    let pty = host.terminal().unwrap();
    assert_eq!(pty.source(), "pty");
    for session in pty.sessions().await.unwrap() {
        let _ = pty.close(&session.id).await;
    }
    host.shutdown().await;
    phone.shutdown().await;
    match result {
        Ok(done) => done.expect("WSL scenario timed out"),
        Err(panic) => std::panic::resume_unwind(panic),
    }
}

async fn catalog(remote: &Client) -> v1::TerminalSessionList {
    let Resp::TerminalSessions(list) = remote
        .call(Req::TerminalSessions(Default::default()))
        .await
        .unwrap()
    else {
        panic!("missing terminal directory")
    };
    list
}

fn input(id: &str, op: &str, command: &str) -> Req {
    Req::TerminalInput(v1::TerminalInputRequest {
        session: id.into(),
        op_id: op.into(),
        bytes: format!("{command}\r").into_bytes(),
    })
}

async fn attach(remote: &Client, id: &str) -> Call {
    remote
        .start(Req::TerminalAttach(v1::TerminalAttachRequest {
            session: id.into(),
            since_rev: 0,
        }))
        .await
        .unwrap()
}

async fn frame(stream: &mut Call, id: &str) -> v1::TerminalFrame {
    let Some(v1::event::Ev::TerminalFrame(frame)) = stream.events.recv().await else {
        panic!("terminal stream ended without the expected frame")
    };
    assert_eq!(frame.session, id);
    frame
}

async fn wait_line(stream: &mut Call, id: &str, expected: &str) {
    timeout(Duration::from_secs(20), async {
        loop {
            let next = frame(stream, id).await;
            assert!(!next.ended, "WSL exited before returning output");
            if next.lines.iter().any(|line| line.text.trim() == expected) {
                return;
            }
        }
    })
    .await
    .expect("missing computed WSL output");
}

async fn history(remote: &Client, id: &str) -> Vec<String> {
    let Resp::TerminalLines(history) = remote
        .call(Req::TerminalHistory(v1::TerminalHistoryRequest {
            session: id.into(),
            lines: 100,
        }))
        .await
        .unwrap()
    else {
        panic!("missing WSL history")
    };
    history.lines.into_iter().map(|line| line.text).collect()
}

async fn check_end(remote: &Client, stream: &mut Call, id: &str) {
    timeout(Duration::from_secs(10), async {
        while !frame(stream, id).await.ended {}
        while catalog(remote).await.sessions.iter().any(|s| s.id == id) {
            sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("closed WSL session still active");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "starts the selected WSL distribution through a paired Windows host"]
async fn paired_wsl_creation_and_reattach() {
    with_pair(create_and_reattach).await;
}

async fn create_and_reattach(host: &Arc<Daemon>, peer: &str, remote: &Client, distro: &str) {
    let label = format!("WSL · {distro}");
    let create = |source: &str, op: &str| {
        Req::TerminalCreate(v1::TerminalCreateRequest {
            source: source.into(),
            op_id: op.into(),
            ..Default::default()
        })
    };
    // Use the host's real choice even for the denied attempt. The
    // view-only directory deliberately omits all creation sources.
    let source = catalog(&super::client(host).await)
        .await
        .sources
        .into_iter()
        .find(|s| s.label == label && s.source.starts_with("wsl/"))
        .expect("test distribution missing from host inventory");
    assert!(unauthorized(
        &remote.call(create(&source.source, "denied")).await
    ));
    host.set_scopes(peer, &["terminals".into()], "").unwrap();
    assert!(catalog(remote).await.sources.contains(&source));
    assert!(matches!(
        remote.call(create("wsl/missing", "stale")).await,
        Err(muster_rpc::Error::Remote {
            code: v1::error::Code::Invalid,
            ..
        })
    ));
    let req = create(&source.source, "create-wsl");
    let Resp::TerminalSession(shell) = remote.call(req.clone()).await.unwrap() else {
        panic!("missing WSL session receipt")
    };
    let id = &shell.id;
    assert!(id.starts_with("pty:wsl-") && shell.source == "pty");
    assert!(matches!(remote.call(req).await.unwrap(), Resp::TerminalSession(s) if s.id == *id));
    let list = catalog(remote).await;
    let mut shells = list.sessions.iter().filter(|s| s.source == "pty");
    let row = shells.next().unwrap();
    assert!(row.id == *id && row.title.starts_with(&label) && shells.next().is_none());

    let mut stream = attach(remote, id).await;
    assert!(frame(&mut stream, id).await.full);
    // Check execution and displayed output independently across a ConPTY repaint.
    let probe = input(
        id,
        "probe",
        r#"muster_runs=$((${muster_runs:-0}+1)) && test "$PWD" = "$HOME" && printf 'linux=%s\n' "$WSL_DISTRO_NAME""#,
    );
    for status in [
        v1::op_result::Status::Applied,
        v1::op_result::Status::Duplicate,
    ] {
        assert!(
            matches!(remote.call(probe.clone()).await.unwrap(), Resp::OpResult(r) if r.status == status as i32)
        );
    }
    let expected = format!("linux={distro}");
    wait_line(&mut stream, id, &expected).await;
    drop(stream);
    remote
        .call(Req::TerminalResize(v1::TerminalResizeRequest {
            session: id.clone(),
            cols: 96,
            rows: 24,
        }))
        .await
        .unwrap();
    let mut stream = attach(remote, id).await;
    let snapshot = frame(&mut stream, id).await;
    assert!(snapshot.full && (snapshot.cols, snapshot.rows) == (96, 24));
    remote
        .call(input(
            id,
            "size",
            r#"printf 'runs=%s size=%s\n' "$muster_runs" "$(stty size)""#,
        ))
        .await
        .unwrap();
    wait_line(&mut stream, id, "runs=1 size=24 96").await;
    assert_eq!(
        history(remote, id)
            .await
            .iter()
            .filter(|line| line.trim() == expected)
            .count(),
        1,
        "resizing must retain exactly one copy of the shell result"
    );

    // Force real overflow across the boundary between scrollback and the screen.
    remote
        .call(input(
            id,
            "rows",
            r"printf 'row-%s\n' 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16",
        ))
        .await
        .unwrap();
    wait_line(&mut stream, id, "row-16").await;
    remote
        .call(Req::TerminalResize(v1::TerminalResizeRequest {
            session: id.clone(),
            cols: 96,
            rows: 12,
        }))
        .await
        .unwrap();
    remote
        .call(input(id, "smaller", "stty size"))
        .await
        .unwrap();
    wait_line(&mut stream, id, "12 96").await;
    let rows: Vec<_> = history(remote, id)
        .await
        .iter()
        .filter_map(|line| line.trim().strip_prefix("row-"))
        .map(|n| n.parse::<u32>().unwrap())
        .collect();
    assert_eq!(rows, (1..=16).collect::<Vec<_>>());
    remote
        .call(Req::TerminalClose(v1::TerminalCloseRequest {
            session: id.clone(),
        }))
        .await
        .unwrap();
    check_end(remote, &mut stream, id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens a disposable WSL tab in packaged Windows Terminal"]
async fn paired_wsl_existing_windows_terminal_tab() {
    with_pair(existing_tab).await;
}

async fn existing_tab(host: &Arc<Daemon>, peer: &str, remote: &Client, distro: &str) {
    let marker = format!("MusterWSL-{:016x}", rand::random::<u64>());
    // Set both the console title and a visible prompt. The shell times
    // out independently if the test cannot discover or drive the tab.
    let startup = format!(
        r#"printf '\033]0\073{marker}\007{marker}\n' && exec env HISTFILE=/dev/null TMOUT=45 /bin/bash --noprofile --norc -i"#
    );
    let wt = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
        .join("Microsoft/WindowsApps/wt.exe");
    let mut launch = tokio::process::Command::new(wt)
        .args([
            "-w",
            "new",
            "new-tab",
            "--title",
            &marker,
            "--",
            "wsl.exe",
            "--distribution",
            distro,
            "--cd",
            "~",
            "--exec",
            "/bin/bash",
            "--noprofile",
            "--norc",
            "-c",
            &startup,
        ])
        .spawn()
        .unwrap();
    let id = timeout(Duration::from_secs(25), async {
        loop {
            if let Some(tab) = catalog(remote)
                .await
                .sessions
                .into_iter()
                .find(|s| s.source == "windows-terminal" && s.title.contains(&marker))
            {
                break tab.id;
            }
            sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("independently launched WSL tab not found");
    assert!(id.starts_with("windows-terminal:"));
    let mut stream = attach(remote, &id).await;
    wait_line(&mut stream, &id, &marker).await;
    assert!(unauthorized(
        &remote.call(input(&id, "denied", "echo denied")).await
    ));
    host.set_scopes(peer, &["terminals".into()], "").unwrap();
    remote
        .call(input(
            &id,
            "probe",
            r#"printf 'linux=%s\n' "$WSL_DISTRO_NAME""#,
        ))
        .await
        .unwrap();
    wait_line(&mut stream, &id, &format!("linux={distro}")).await;
    remote.call(input(&id, "exit", "exit")).await.unwrap();
    check_end(remote, &mut stream, &id).await;
    let _ = timeout(Duration::from_secs(3), launch.wait()).await;
}
