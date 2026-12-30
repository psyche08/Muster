//! Per-provider Agents access over a real link: a phone granted Agents for
//! Codex only sees, reads and drives Codex sessions on the desktop, is
//! refused Claude sessions and terminals, and its open watch ends once the
//! admin switches Agents off.

use std::io::Write;
use std::time::{Duration, Instant};

use muster_core::roster::DeviceKind;
use muster_proto::v1::{self, request::Req, response::Resp};
use muster_rpc::Client;
use musterd::{Daemon, DaemonConfig};

const CODEX: &str = "0f8d6b3a-2f0e-4c53-9d1a-3a4b5c6d7e8f";
const CLAUDE: &str = "a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d";

async fn relay() -> String {
    let server = muster_relay::RelayServer::bind(
        "127.0.0.1:0".parse().unwrap(),
        muster_relay::RelayOptions::default(),
    )
    .await
    .unwrap();
    let addr = server.udp_addr().unwrap();
    tokio::spawn(async move {
        let _ = server.serve().await;
    });
    addr.to_string()
}

fn config(dir: &std::path::Path, relay: Option<String>, name: &str) -> DaemonConfig {
    let mut config = DaemonConfig::new(dir);
    config.bind = "127.0.0.1:0".parse().unwrap();
    config.relay = relay;
    config.name = name.into();
    config.kind = DeviceKind::Desktop;
    config.allow_loopback = true;
    config.agent = Some(muster_agent::AgentConfig {
        codex_home: Some(dir.join("codex")),
        claude_home: Some(dir.join("claude")),
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_millis(50),
        rescan: Duration::from_millis(200),
        ..Default::default()
    });
    config.terminal = Some(muster_terminal::TerminalKind::Pty(
        muster_terminal::pty::PtyConfig {
            shell: "/bin/sh".into(),
            cols: 40,
            rows: 8,
            ..Default::default()
        },
    ));
    config
}

/// One Codex and one Claude transcript under `dir`; returns the Codex file.
fn transcripts(dir: &std::path::Path) -> std::path::PathBuf {
    let day = dir.join("codex/sessions/2026/09/29");
    std::fs::create_dir_all(&day).unwrap();
    let codex = day.join(format!("rollout-2026-09-29T10-00-00-{CODEX}.jsonl"));
    let mut file = std::fs::File::create(&codex).unwrap();
    writeln!(
        file,
        r#"{{"type":"session_meta","payload":{{"id":"{CODEX}","cwd":{}}}}}"#,
        serde_json::json!(dir)
    )
    .unwrap();
    writeln!(file, r#"{{"type":"turn_context","payload":{{}}}}"#).unwrap();
    append_codex(&codex, "hello codex");
    let project = dir.join("claude/projects/-repo");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join(format!("{CLAUDE}.jsonl")),
        format!(
            "{{\"type\":\"user\",\"cwd\":{},\"message\":{{\"role\":\"user\",\"content\":\"hello claude\"}}}}\n",
            serde_json::json!(dir)
        ),
    )
    .unwrap();
    codex
}

fn append_codex(path: &std::path::Path, text: &str) {
    let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    writeln!(
        file,
        r#"{{"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"{text}"}}]}}}}"#
    )
    .unwrap();
}

async fn client(daemon: &Daemon) -> Client {
    Client::new(muster_local::connect(&daemon.socket_path()).await.unwrap())
}

fn unauthorized<T: std::fmt::Debug>(result: &Result<T, muster_rpc::Error>) -> bool {
    matches!(
        result,
        Err(muster_rpc::Error::Remote {
            code: v1::error::Code::Unauthorized,
            ..
        })
    )
}

async fn sessions(remote: &Client, provider: &str) -> Result<Vec<String>, muster_rpc::Error> {
    match remote
        .call(Req::AgentList(v1::AgentListRequest {
            limit: 0,
            provider: provider.into(),
            ..Default::default()
        }))
        .await?
    {
        Resp::AgentSessions(page) => Ok(page.sessions.into_iter().map(|s| s.id).collect()),
        other => panic!("{other:?}"),
    }
}

async fn watch_page(watch: &mut muster_rpc::Call, timeout: Duration) -> v1::AgentSessionPage {
    let event = tokio::time::timeout(timeout, watch.events.recv())
        .await
        .expect("catalog deadline")
        .expect("catalog stream");
    match event {
        v1::event::Ev::AgentEvent(v1::AgentEvent {
            ev: Some(v1::agent_event::Ev::ListChanged(page)),
        }) => page,
        _ => panic!("expected a catalog page"),
    }
}

async fn pair_phone(ca: &Client, cb: Client, scopes: &[&str]) -> v1::PendingJoin {
    // A creates the network and invites; B joins as a phone.
    ca.call(Req::NetworkCreate(v1::NetworkCreateRequest {
        name: "home".into(),
        vnet_cidr: String::new(),
    }))
    .await
    .unwrap();
    let Resp::InviteText(invite) = ca
        .call(Req::NetworkInvite(v1::NetworkInviteRequest {
            ttl_secs: 120,
        }))
        .await
        .unwrap()
    else {
        panic!()
    };
    let join = tokio::spawn(async move {
        let call = cb
            .start(Req::NetworkJoin(v1::NetworkJoinRequest {
                invite_text: invite.text,
                device_name: "bravo".into(),
                device_kind: "phone".into(),
            }))
            .await
            .unwrap();
        call.finish().await
    });
    let started = Instant::now();
    let pending = loop {
        let Resp::PendingJoins(p) = ca
            .call(Req::NetworkPending(v1::NetworkPendingRequest {}))
            .await
            .unwrap()
        else {
            panic!()
        };
        if let Some(join) = p.joins.into_iter().next() {
            break join;
        }
        assert!(started.elapsed() < Duration::from_secs(20), "no join");
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    ca.call(Req::NetworkDecide(v1::NetworkDecideRequest {
        device_id: pending.device_id.clone(),
        approve: true,
        scopes: scopes.iter().map(|scope| scope.to_string()).collect(),
        reason: String::new(),
    }))
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(30), join)
        .await
        .unwrap()
        .unwrap()
        .unwrap();

    pending
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires tmux and a non-root user; opens only a disposable isolated shell"]
async fn paired_standalone_tmux_uses_terminal_grants_and_one_creation_per_operation() {
    use muster_core::SoftSigner;
    use std::sync::Arc;
    let root = tempfile::tempdir_in("/tmp").unwrap();
    let relay = relay().await;
    let start = |name: &str| {
        let mut cfg = config(&root.path().join(name), Some(relay.clone()), name);
        cfg.agent = None;
        cfg.cloud = false;
        cfg.terminal = Some(muster_terminal::TerminalKind::StandaloneTmux(
            muster_terminal::tmux::Standalone::local(&cfg.dir).unwrap(),
        ));
        Daemon::start_with(
            cfg,
            Arc::new(musterd::DefaultPlatform),
            Some(Arc::new(SoftSigner::generate())),
        )
    };
    let a = start("alpha").await.unwrap();
    let b = start("bravo").await.unwrap();
    let pending = pair_phone(&client(&a).await, client(&b).await, &["terminal.view"]).await;
    let (send, recv) = tokio::time::timeout(
        Duration::from_secs(15),
        b.node()
            .open(a.device_id(), musterd::SERVICE, musterd::SERVICE_VERSION),
    )
    .await
    .unwrap()
    .unwrap();
    let remote = Client::new(tokio::io::join(recv, send));
    let catalog = Req::TerminalSessions(Default::default());
    a.policy().write().unwrap().offer_terminal = false;
    assert!(unauthorized(&remote.call(catalog.clone()).await));
    a.policy().write().unwrap().offer_terminal = true;
    let Resp::TerminalSessions(list) = remote.call(catalog.clone()).await.unwrap() else {
        panic!()
    };
    assert!(list.sources.is_empty());
    let create = Req::TerminalCreate(v1::TerminalCreateRequest {
        source: "tmux".into(),
        op_id: "create-shell".into(),
        ..Default::default()
    });
    assert!(unauthorized(&remote.call(create.clone()).await));
    a.set_scopes(&pending.device_id, &["terminals".into()], "")
        .unwrap();
    let Resp::TerminalSessions(list) = remote.call(catalog.clone()).await.unwrap() else {
        panic!()
    };
    assert_eq!(list.sources[0].source, "tmux");
    assert!(
        list.sessions.is_empty() && list.errors.is_empty(),
        "{list:?}"
    );
    let Resp::TerminalSession(shell) = remote.call(create.clone()).await.unwrap() else {
        panic!()
    };
    assert!(shell.id.starts_with("tmux:tmux-v1-"));
    assert!(
        matches!(remote.call(create).await.unwrap(), Resp::TerminalSession(s) if s.id == shell.id)
    );
    let Resp::TerminalSessions(list) = remote.call(catalog.clone()).await.unwrap() else {
        panic!()
    };
    assert_eq!(list.sessions.len(), 1);
    assert_eq!(list.sessions[0].id, shell.id);
    let mut stream = remote
        .start(Req::TerminalAttach(v1::TerminalAttachRequest {
            session: shell.id.clone(),
            since_rev: 0,
        }))
        .await
        .unwrap();
    let first = tokio::time::timeout(Duration::from_secs(8), stream.events.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(
        matches!(first, v1::event::Ev::TerminalFrame(f) if f.session == shell.id && f.native_sources.is_empty() && f.desktop_attach_command.is_empty())
    );
    drop(stream);
    remote
        .call(Req::TerminalResize(v1::TerminalResizeRequest {
            session: shell.id.clone(),
            cols: 90,
            rows: 25,
        }))
        .await
        .unwrap();
    remote
        .call(Req::TerminalInput(v1::TerminalInputRequest {
            session: shell.id.clone(),
            op_id: "math".into(),
            bytes: b"echo $((32000+57))\r".to_vec(),
        }))
        .await
        .unwrap();
    let output = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let Resp::TerminalLines(lines) = remote
                .call(Req::TerminalHistory(v1::TerminalHistoryRequest {
                    session: shell.id.clone(),
                    lines: 100,
                }))
                .await
                .unwrap()
            else {
                panic!()
            };
            if lines.lines.iter().any(|l| l.text.trim() == "32057") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    })
    .await;
    remote
        .call(Req::TerminalClose(v1::TerminalCloseRequest {
            session: shell.id,
        }))
        .await
        .unwrap();
    let Resp::TerminalSessions(list) = remote.call(catalog).await.unwrap() else {
        panic!()
    };
    assert!(list.sessions.is_empty());
    output.expect("terminal did not receive input after detach");
}

#[cfg(windows)]
#[path = "access/wsl.rs"]
mod wsl;

#[cfg(windows)]
async fn windows_terminal_pair(
    root: &std::path::Path,
) -> (
    std::sync::Arc<Daemon>,
    std::sync::Arc<Daemon>,
    Client,
    v1::PendingJoin,
) {
    use muster_core::SoftSigner;
    use std::sync::Arc;
    let relay = relay().await;
    let start = |name: &str| {
        let mut cfg = config(&root.join(name), Some(relay.clone()), name);
        cfg.agent = None;
        cfg.cloud = false;
        cfg.terminal = Some(muster_terminal::TerminalKind::Pty(Default::default()));
        cfg.additional_terminals
            .push(musterd::windows_terminal::adapter(
                env!("CARGO_BIN_EXE_musterd").into(),
            ));
        Daemon::start_with(
            cfg,
            Arc::new(musterd::DefaultPlatform),
            Some(Arc::new(SoftSigner::generate())),
        )
    };
    let a = start("alpha").await.unwrap();
    let b = start("bravo").await.unwrap();
    let pending = pair_phone(&client(&a).await, client(&b).await, &["terminal.view"]).await;
    let (send, recv) = tokio::time::timeout(
        Duration::from_secs(15),
        b.node()
            .open(a.device_id(), musterd::SERVICE, musterd::SERVICE_VERSION),
    )
    .await
    .unwrap()
    .unwrap();
    let remote = Client::new(tokio::io::join(recv, send));
    let catalog = Req::TerminalSessions(Default::default());
    a.policy().write().unwrap().offer_terminal = false;
    assert!(unauthorized(&remote.call(catalog.clone()).await));
    a.policy().write().unwrap().offer_terminal = true;
    let Resp::TerminalSessions(list) = remote.call(catalog.clone()).await.unwrap() else {
        panic!()
    };
    assert!(list.sources.is_empty());
    (a, b, remote, pending)
}

#[cfg(windows)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "opens an ordinary disposable Windows Terminal tab and pairs two software identities"]
async fn paired_windows_terminal_existing_tab() {
    let root = tempfile::tempdir().unwrap();
    let (a, b, remote, pending) = windows_terminal_pair(root.path()).await;
    let catalog = Req::TerminalSessions(Default::default());
    assert!(unauthorized(
        &remote
            .call(Req::TerminalCreate(v1::TerminalCreateRequest {
                source: "windows-terminal".into(),
                op_id: "no-create".into(),
                ..Default::default()
            }))
            .await
    ));

    // Start cmd directly through wt, without the Muster shell launcher.
    // Only the disposable window has this fresh test marker.
    let marker = format!("MusterFixture-{:016x}", rand::random::<u64>());
    let wt = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
        .join("Microsoft/WindowsApps/wt.exe");
    let mut launch = tokio::process::Command::new(wt)
        .args([
            "-w", "new", "new-tab", "--", "cmd.exe", "/d", "/k", "title", &marker,
        ])
        .spawn()
        .unwrap();
    let id = tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let Resp::TerminalSessions(list) = remote.call(catalog.clone()).await.unwrap() else {
                panic!()
            };
            if let Some(s) = list
                .sessions
                .iter()
                .find(|s| s.title.contains(&marker) && s.source == "windows-terminal")
            {
                break s.id.clone();
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    })
    .await
    .expect("ordinary cmd tab missing");
    let mut stream = remote
        .start(Req::TerminalAttach(v1::TerminalAttachRequest {
            session: id.clone(),
            since_rev: 0,
        }))
        .await
        .unwrap();
    let first = tokio::time::timeout(Duration::from_secs(5), stream.events.recv())
        .await
        .unwrap();
    assert!(
        matches!(first, Some(v1::event::Ev::TerminalFrame(ref f)) if f.full && f.session == id)
    );
    let input = |op: &str, bytes: &[u8]| {
        Req::TerminalInput(v1::TerminalInputRequest {
            session: id.clone(),
            op_id: op.into(),
            bytes: bytes.to_vec(),
        })
    };
    assert!(unauthorized(
        &remote.call(input("read-only", b"echo denied\r")).await
    ));
    a.set_scopes(&pending.device_id, &["terminals".into()], "")
        .unwrap();
    let Resp::TerminalSessions(list) = remote.call(catalog.clone()).await.unwrap() else {
        panic!()
    };
    assert!(list.sources.iter().any(|s| s.source == "windows-terminal"));
    assert!(list.sources.iter().any(|s| s.source == "pty"));
    let command = input("compute", b"set /a 80000+73\r");
    for _ in 0..2 {
        let Resp::OpResult(result) = remote.call(command.clone()).await.unwrap() else {
            panic!()
        };
        assert!(matches!(result.status, 0 | 1));
    }
    tokio::time::timeout(Duration::from_secs(8), async {
        while let Some(event) = stream.events.recv().await {
            if let v1::event::Ev::TerminalFrame(f) = event
                && f.lines.iter().any(|l| l.text.trim() == "80073")
            {
                return;
            }
        }
        panic!("watch ended early")
    })
    .await
    .unwrap();
    let Resp::TerminalLines(lines) = remote
        .call(Req::TerminalHistory(v1::TerminalHistoryRequest {
            session: id.clone(),
            lines: 100,
        }))
        .await
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(
        lines
            .lines
            .iter()
            .filter(|l| l.text.trim() == "80073")
            .count(),
        1
    );
    let mut directory = remote
        .start(Req::TerminalSessions(v1::TerminalSessionsRequest {
            watch: true,
        }))
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(3), directory.events.recv())
            .await
            .unwrap()
            .is_some()
    );
    a.policy().write().unwrap().offer_terminal = false;
    for mut watch in [stream, directory] {
        let ended = tokio::time::timeout(Duration::from_secs(4), async {
            while watch.events.recv().await.is_some() {}
            watch.finish().await
        })
        .await
        .expect("withdrawn terminal watch should stop even while idle");
        assert!(unauthorized(&ended));
    }
    a.policy().write().unwrap().offer_terminal = true;
    remote.call(input("exit", b"exit\r")).await.unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(3), launch.wait()).await;
    let create = Req::TerminalCreate(v1::TerminalCreateRequest {
        source: "windows-terminal".into(),
        op_id: "new-window".into(),
        ..Default::default()
    });
    let Resp::TerminalSession(created) = remote.call(create.clone()).await.unwrap() else {
        panic!("missing window receipt")
    };
    assert!(created.id.starts_with("windows-terminal:"));
    assert_ne!(created.id, id);
    let Resp::TerminalSession(replay) = remote.call(create).await.unwrap() else {
        panic!("missing replay receipt")
    };
    assert_eq!(created.id, replay.id);
    let close = Req::TerminalInput(v1::TerminalInputRequest {
        op_id: "exit-new".into(),
        session: created.id,
        bytes: b"exit\r".to_vec(),
    });
    remote.call(close).await.unwrap();
    a.shutdown().await;
    b.shutdown().await;
}

#[cfg(target_os = "macos")]
async fn paired_desktop_fixture(
    scopes: &[&str],
) -> (
    tempfile::TempDir,
    tempfile::TempDir,
    std::sync::Arc<Daemon>,
    std::sync::Arc<Daemon>,
) {
    let host_dir = tempfile::tempdir().unwrap();
    let phone_dir = tempfile::tempdir().unwrap();
    let mut host_config = config(host_dir.path(), Some(relay().await), "Test display");
    let mut phone_config = config(phone_dir.path(), None, "Test viewer");
    phone_config.kind = DeviceKind::Phone;
    for cfg in [&mut host_config, &mut phone_config] {
        cfg.agent = None;
        cfg.terminal = None;
        cfg.cloud = false;
    }
    let platform = std::sync::Arc::new(musterd::DefaultPlatform);
    let host = Daemon::start_with(host_config, platform.clone(), None)
        .await
        .unwrap();
    let phone = Daemon::start_with(phone_config, platform, None)
        .await
        .unwrap();
    let viewer = client(&phone).await;
    pair_phone(&client(&host).await, viewer, scopes).await;
    (host_dir, phone_dir, host, phone)
}

#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_viewer_confirms_and_receives_synthetic_frame_and_pointer_receipt() {
    exercise_native_stream(None).await;
}
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn configured_native_viewer_confirms_and_receives_frame_and_pointer() {
    exercise_native_stream(Some(v1::DesktopStreamSettings {
        long_edge: 1920,
        fps: 15,
        bitrate_kbps: 5000,
        jpeg_quality: 85,
        show_cursor: false,
    }))
    .await;
}
#[cfg(target_os = "macos")]
async fn exercise_native_stream(settings: Option<v1::DesktopStreamSettings>) {
    use muster_net::remote_desktop::{Access, Handler, Session};
    use v1::{desktop_session_request::Action, event::Ev};
    struct Pattern {
        received: tokio::sync::Notify,
        expected_hello: Vec<u8>,
    }
    impl Handler for Pattern {
        fn console_ready(&self) -> bool {
            true
        }
        fn serve<'a>(
            &'a self,
            _: muster_core::DeviceId,
            s: &'a mut Session,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
            Box::pin(async move {
                assert_eq!(
                    s.recv_control().await.unwrap().unwrap(),
                    self.expected_hello
                );
                let mut occupied = b"MDB1".to_vec();
                occupied.extend_from_slice(&[7; 32]);
                s.send_control(&occupied).await.unwrap();
                assert_eq!(s.recv_control().await.unwrap().unwrap(), b"confirm-replace");
                s.send_control(b"JPG1").await.unwrap();
                let bytes = vec![0x42; 16 * 1024 + 5];
                while let Ok(Some(batch)) = s.recv_control().await {
                    if batch == [b'N', 1, 0, 42, 0, 64, 0] {
                        self.received.notify_one();
                    }
                    if s.send_control(&(bytes.len() as u32).to_be_bytes())
                        .await
                        .is_err()
                    {
                        return;
                    }
                    for chunk in bytes.chunks(12 * 1024) {
                        if s.send_control(chunk).await.is_err() {
                            return;
                        }
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
        }
    }
    let (_a, _b, host, phone) = paired_desktop_fixture(&[]).await;
    let pattern = std::sync::Arc::new(Pattern {
        received: Default::default(),
        expected_hello: settings
            .unwrap_or(v1::DesktopStreamSettings::ORIGINAL)
            .hello(),
    });
    let _offer = host
        .node()
        .share_remote_desktop(phone.device_id(), Access::ViewAndMouse, pattern.clone())
        .unwrap();
    let client = client(&phone).await;
    let request = |action| {
        Req::DesktopSession(v1::DesktopSessionRequest {
            device: host.device_id().to_hex(),
            action: Some(action),
        })
    };
    let action = match settings {
        Some(profile) => Action::ViewConfigured(v1::ConfiguredDesktopViewer {
            session: 87,
            settings: Some(profile),
        }),
        None => Action::ViewNative(87),
    };
    let mut call = client.start(request(action)).await.unwrap();
    tokio::time::timeout(Duration::from_secs(45), async {
        let mut frame = false;
        while let Some(event) = call.events.recv().await {
            match event {
                Ev::DesktopSession(p) if p.takeover.is_some() => {
                    client
                        .call(request(Action::ConfirmTakeover(
                            p.takeover.unwrap().confirmation,
                        )))
                        .await
                        .unwrap();
                }
                Ev::DesktopFrame(bytes) => {
                    assert_eq!(bytes, vec![0x42; 16 * 1024 + 5]);
                    frame = true;
                }
                Ev::DesktopSession(p) if p.mouse => {
                    assert!(frame);
                    client
                        .call(request(Action::Pointer(v1::DesktopPointer {
                            session: 87,
                            kind: 1,
                            x: 42,
                            y: 64,
                            scroll: 0,
                        })))
                        .await
                        .unwrap();
                    pattern.received.notified().await;
                    return;
                }
                _ => {}
            }
        }
        panic!(
            "fixture ended before mouse receipt: {:?}",
            call.finish().await
        );
    })
    .await
    .unwrap();
}
#[cfg(target_os = "macos")]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires an unlocked physical Mac with Screen Recording consent"]
async fn native_paired_phone_receives_a_real_display_frame() {
    let (_a, _b, host, phone) = paired_desktop_fixture(&["desktop.view"]).await;
    // Request exactly one frame. The regular viewer automatically requests another.
    tokio::time::timeout(Duration::from_secs(45), async {
        let mut session = phone
            .node()
            .open_remote_desktop(host.device_id())
            .await
            .expect("paired Mac host admission");
        session.send_control(b"MDJ1").await.unwrap();
        let response = session
            .recv_control()
            .await
            .unwrap()
            .expect("host capture status");
        if response == b"capture-unavailable" {
            session.send_control(b"received").await.unwrap();
            panic!(
                "Mac capture unavailable under the current identity or Screen Recording permission"
            );
        }
        assert_eq!(response, b"JPG0", "explicit view-only profile");
        session.send_control(b"N").await.unwrap();
        let header = session.recv_control().await.unwrap().expect("frame header");
        let size = u32::from_be_bytes(header.try_into().unwrap()) as usize;
        assert!((4..=768 * 1024).contains(&size));
        let mut bytes = Vec::with_capacity(size);
        while bytes.len() < size {
            let part = session.recv_control().await.unwrap().expect("frame chunk");
            assert_eq!(part.len(), (size - bytes.len()).min(12 * 1024));
            bytes.extend(part);
        }
        assert!(bytes.starts_with(&[0xff, 0xd8]) && bytes.ends_with(&[0xff, 0xd9]));
        eprintln!("Received one display JPEG ({size} bytes)");
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn agents_are_granted_per_provider_and_withdrawn_from_open_watches() {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info"))
        .is_test(true)
        .try_init();
    let relay = relay().await;
    let dir_a = tempfile::tempdir().unwrap();
    let dir_b = tempfile::tempdir().unwrap();
    let codex_file = transcripts(dir_a.path());
    let mut alpha = config(dir_a.path(), Some(relay.clone()), "alpha");
    alpha.agent.as_mut().unwrap().cli_runtime = Some(
        muster_agent::cli::runtime::NativeRuntime::with_programs(
            &dir_a.path().join("orca"),
            [("codex".into(), std::path::PathBuf::from("/bin/true"))]
                .into_iter()
                .collect(),
        )
        .unwrap(),
    );
    let a = Daemon::start_with(alpha, std::sync::Arc::new(musterd::DefaultPlatform), None)
        .await
        .unwrap();
    {
        // A new Windows host offers its agents and terminals only once its
        // owner says so. The grants below decide, not that switch.
        let mut policy = a.policy().write().unwrap();
        policy.offer_agent = true;
        policy.offer_terminal = true;
    }
    let b = Daemon::start_with(
        config(dir_b.path(), None, "bravo"),
        std::sync::Arc::new(musterd::DefaultPlatform),
        None,
    )
    .await
    .unwrap();
    let ca = client(&a).await;
    let cb = client(&b).await;

    let pending = pair_phone(&ca, cb, &["agents", "agents:codex", "chats:claude"]).await;

    let (send, recv) = tokio::time::timeout(
        Duration::from_secs(15),
        b.node()
            .open(a.device_id(), musterd::SERVICE, musterd::SERVICE_VERSION),
    )
    .await
    .unwrap()
    .unwrap();
    let remote = Client::new(tokio::io::join(recv, send));
    for action in [
        v1::multica_request::Action::Check,
        v1::multica_request::Action::Install,
        v1::multica_request::Action::Save,
        v1::multica_request::Action::Progress,
    ] {
        assert!(unauthorized(
            &remote
                .call(Req::Multica(v1::MulticaRequest {
                    action: action as i32,
                    ..Default::default()
                }))
                .await
        ));
    }

    assert!(unauthorized(
        &remote
            .call(Req::MulticaMutation(v1::MulticaMutation::default()))
            .await
    ));
    assert!(unauthorized(
        &remote
            .call(Req::MulticaBrowse(v1::MulticaBrowseRequest::default()))
            .await
    ));

    for unattended in [false, true] {
        assert!(unauthorized(
            &remote
                .call(Req::DesktopUpdateLease(v1::DesktopUpdateLeaseRequest {
                    unattended
                }))
                .await
        ));
    }

    for action in [
        v1::desktop_session_request::Action::ShareView(v1::Ack {}),
        v1::desktop_session_request::Action::ShareMouse(v1::Ack {}),
        v1::desktop_session_request::Action::ViewInWindow(1),
        v1::desktop_session_request::Action::ViewConfiguredWindow(v1::ConfiguredDesktopWindow {
            window: 1,
            settings: Some(v1::DesktopStreamSettings::ORIGINAL),
        }),
    ] {
        assert!(unauthorized(
            &remote
                .call(Req::DesktopSession(v1::DesktopSessionRequest {
                    device: String::new(),
                    action: Some(action)
                }))
                .await
        ));
    }

    // A desktop provider grant does not authorize starting a CLI side fork.
    assert!(unauthorized(
        &remote
            .call(Req::AgentSideQuestion(v1::AgentSideQuestionRequest {
                session: CODEX.into(),
                question: "Why?".into(),
                ..Default::default()
            }))
            .await
    ));

    // A itself sees both providers once its scanner has found them.
    let started = Instant::now();
    while sessions(&ca, "").await.unwrap().len() < 2 {
        assert!(started.elapsed() < Duration::from_secs(10), "no sessions");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let orca_id = a
        .agent()
        .unwrap()
        .cli_source()
        .unwrap()
        .create(
            dir_a.path().to_str().unwrap(),
            "codex",
            "create-local",
            &Default::default(),
        )
        .await
        .unwrap();
    assert!(unauthorized(&sessions(&remote, "orca").await));
    assert!(unauthorized(
        &remote
            .call(Req::OrcaCreate(v1::OrcaCreateRequest {
                op_id: "denied-create".into(),
                directory: dir_a.path().display().to_string(),
                agent: "codex".into(),
                env: Default::default(),
                ..Default::default()
            }))
            .await
    ));
    // A desktop session needs Agent control of its provider (ADR 0007):
    // Claude is refused before the request is read; Codex passes
    // authorization and is refused only for its (empty) first message.
    let create = |provider: &str| {
        Req::AgentNativeCreate(v1::AgentNativeCreateRequest {
            op_id: format!("remote-create-{provider}"),
            provider: provider.into(),
            directory: dir_a.path().display().to_string(),
            prompt: String::new(),
            ..Default::default()
        })
    };
    assert!(unauthorized(&remote.call(create("claude")).await));
    let codex = remote.call(create("codex")).await;
    assert!(codex.is_err() && !unauthorized(&codex), "{codex:?}");
    assert!(unauthorized(
        &remote
            .call(Req::AgentSend(v1::AgentSendRequest {
                op_id: "denied-orca-send".into(),
                session: orca_id.clone(),
                text: "must not run".into(),
                ..Default::default()
            }))
            .await
    ));
    assert_eq!(a.agent().unwrap().cli_source().unwrap().list().len(), 1);

    // Listing: Codex only, and asking for Claude by name is refused.
    assert_eq!(sessions(&remote, "").await.unwrap(), [CODEX]);
    assert_eq!(sessions(&remote, "codex").await.unwrap(), [CODEX]);
    // A Codex agent grant alone must not reveal ChatGPT work titles or
    // permit an exact Dot ID to bypass chat access.
    let dot = "codex-chat-dot:11111111-1111-4111-8111-111111111111";
    assert!(unauthorized(
        &sessions(&remote, muster_agent::desktop_chat::DOTS_PROVIDER).await
    ));
    for req in [
        Req::AgentChatOpen(v1::AgentChatOpenRequest {
            provider: "codex".into(),
            chat: dot.into(),
            ..Default::default()
        }),
        Req::AgentMessages(v1::AgentMessagesRequest {
            session: dot.into(),
            ..Default::default()
        }),
    ] {
        assert!(unauthorized(&remote.call(req).await));
    }
    // Search is the same provider-scoped read, including body results.
    let Resp::AgentSessions(search) = remote
        .call(Req::AgentList(v1::AgentListRequest {
            query: "hello".into(),
            limit: 100,
            ..Default::default()
        }))
        .await
        .unwrap()
    else {
        panic!("search response")
    };
    assert_eq!(search.query, "hello");
    assert_eq!(
        search
            .sessions
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>(),
        [CODEX]
    );
    assert!(unauthorized(
        &remote
            .call(Req::AgentList(v1::AgentListRequest {
                provider: "claude".into(),
                query: "hello".into(),
                ..Default::default()
            }))
            .await
    ));

    assert!(unauthorized(&sessions(&remote, "claude").await));

    // The merged desktop-chat RPCs also honor their named provider before
    // any catalog enumeration, history traversal or application selection.
    for full_history in [false, true] {
        assert!(unauthorized(
            &remote
                .call(Req::AgentChats(v1::AgentChatsRequest {
                    provider: "claude".into(),
                    full_history,
                    ..Default::default()
                }))
                .await
        ));
    }
    assert!(unauthorized(
        &remote
            .call(Req::AgentChatOpen(v1::AgentChatOpenRequest {
                provider: "claude".into(),
                ..Default::default()
            }))
            .await
    ));

    // Reading follows the session's provider.
    let read = |session: &str| {
        remote.call(Req::AgentMessages(v1::AgentMessagesRequest {
            session: session.into(),
            tail: 10,
            before_id: String::new(),
            ..Default::default()
        }))
    };
    assert!(matches!(read(CODEX).await, Ok(Resp::AgentMessages(_))));
    assert!(unauthorized(&read(CLAUDE).await));
    assert!(unauthorized(
        &remote
            .call(Req::AgentFiles(v1::AgentFilesRequest {
                session: CLAUDE.into(),
                path: String::new(),
            }))
            .await
    ));

    // Control too: Claude is refused before anything runs; Codex passes
    // authorization and then fails for lack of a desktop app here.
    let send_to = |session: &str, op: &str| {
        remote.call(Req::AgentSend(v1::AgentSendRequest {
            op_id: op.into(),
            session: session.into(),
            text: "hi".into(),
            attachments: Vec::new(),
            release_unconfirmed: String::new(),
        }))
    };
    assert!(unauthorized(&send_to(CLAUDE, "op-claude").await));
    // An unlocked desktop uses ordinary provider authorization even when
    // temporary unlocking is disabled. No Locked Use switch is required.
    let codex_send = send_to(CODEX, "op-unlocked-policy-off").await;
    assert!(!unauthorized(&codex_send), "{codex_send:?}");

    // Terminals were not granted.
    assert!(unauthorized(
        &remote
            .call(Req::TerminalSessions(v1::TerminalSessionsRequest::default()))
            .await
    ));
    for request in [
        Req::TerminalCreate(v1::TerminalCreateRequest {
            source: "ghostty".into(),
            op_id: "denied-native-create".into(),
            ..Default::default()
        }),
        Req::TerminalAttach(v1::TerminalAttachRequest {
            session: "ghostty:fixture".into(),
            since_rev: 0,
        }),
        Req::TerminalHistory(v1::TerminalHistoryRequest {
            session: "ghostty:fixture".into(),
            lines: 10,
        }),
        Req::TerminalInput(v1::TerminalInputRequest {
            session: "ghostty:fixture".into(),
            bytes: b"never".to_vec(),
            op_id: "denied-native-input".into(),
        }),
        Req::TerminalResize(v1::TerminalResizeRequest {
            session: "ghostty:fixture".into(),
            cols: 80,
            rows: 24,
        }),
        Req::TerminalClose(v1::TerminalCloseRequest {
            session: "ghostty:fixture".into(),
        }),
    ] {
        assert!(
            unauthorized(&remote.call(request).await),
            "authorization must precede source lookup or native work"
        );
    }

    // A scoped CLI grant opens only the recorded native provider. Explicit
    // selection overrides a leftover aggregate. Both the legacy and unfiltered
    // catalogs apply that same boundary.
    ca.call(Req::NetworkSetScopes(v1::NetworkSetScopesRequest {
        device_id: pending.device_id.clone(),
        scopes: ["agents", "agents:orca", "agents:codex-cli"]
            .map(str::to_owned)
            .into(),
        role: "member".into(),
    }))
    .await
    .unwrap();
    let only_orca = std::slice::from_ref(&orca_id);
    assert_eq!(sessions(&remote, "codex-cli").await.unwrap(), only_orca);
    assert_eq!(sessions(&remote, "orca").await.unwrap(), only_orca);
    assert_eq!(sessions(&remote, "").await.unwrap(), only_orca);
    assert!(matches!(read(&orca_id).await, Ok(Resp::AgentMessages(_))));
    let create_cli = |agent: &str| {
        remote.call(Req::OrcaCreate(v1::OrcaCreateRequest {
            op_id: "same-cli-create".into(),
            agent: agent.into(),
            directory: dir_a.path().display().to_string(),
            ..Default::default()
        }))
    };
    let Resp::OpResult(created) = create_cli("codex-cli").await.unwrap() else {
        panic!("CLI create")
    };
    assert_eq!(created.status(), v1::op_result::Status::Applied);
    assert!(created.result_id.starts_with("codex-cli:"));
    let Resp::OpResult(replayed) = create_cli("codex").await.unwrap() else {
        panic!("CLI replay")
    };
    assert_eq!(replayed.status(), v1::op_result::Status::Duplicate);
    assert_eq!(replayed.result_id, created.result_id);
    assert!(unauthorized(&sessions(&remote, "claude-cli").await));
    assert!(unauthorized(&sessions(&remote, "codex").await));
    assert!(unauthorized(
        &remote
            .call(Req::OrcaCreate(v1::OrcaCreateRequest {
                op_id: "wrong-provider".into(),
                agent: "claude".into(),
                directory: dir_a.path().display().to_string(),
                ..Default::default()
            }))
            .await
    ));
    ca.call(Req::NetworkSetScopes(v1::NetworkSetScopesRequest {
        device_id: pending.device_id.clone(),
        scopes: vec![
            "agents".into(),
            "agents:codex".into(),
            "agents:claude".into(),
            // A provider removed in ADR 0013: a roster that still grants it
            // is accepted, and the grant matches nothing.
            "agents:catdesk".into(),
        ],
        role: "member".into(),
    }))
    .await
    .unwrap();
    let all_desktop = sessions(&remote, "").await.unwrap();
    assert!(all_desktop.contains(&CODEX.to_string()) && all_desktop.contains(&CLAUDE.to_string()));
    assert!(
        !all_desktop.iter().any(|id| muster_agent::cli::is_cli(id)),
        "all Desktop scopes must not leak CLI sessions"
    );
    let mut catalog = remote
        .start(Req::AgentWatch(v1::AgentWatchRequest {
            catalog_only: true,
            ..Default::default()
        }))
        .await
        .unwrap();
    let initial = watch_page(&mut catalog, Duration::from_secs(3)).await;
    assert!(initial.sessions.iter().any(|s| s.id == CLAUDE));
    ca.call(Req::NetworkSetScopes(v1::NetworkSetScopesRequest {
        device_id: pending.device_id.clone(),
        scopes: vec!["agents".into(), "agents:codex".into()],
        role: "member".into(),
    }))
    .await
    .unwrap();

    // A narrower provider grant bypasses the ordinary five-second interval.
    let restricted = watch_page(&mut catalog, Duration::from_secs(2)).await;
    assert_eq!(restricted.sessions.len(), 1);
    assert_eq!(restricted.sessions[0].id, CODEX);
    catalog.cancel().await;

    // A watch of every session shows Codex only.
    let mut watch = remote
        .start(Req::AgentWatch(v1::AgentWatchRequest {
            session: String::new(),
            ..Default::default()
        }))
        .await
        .unwrap();
    let Some(v1::event::Ev::AgentEvent(v1::AgentEvent {
        ev: Some(v1::agent_event::Ev::ListChanged(page)),
    })) = tokio::time::timeout(Duration::from_secs(5), watch.events.recv())
        .await
        .unwrap()
    else {
        panic!("the watch starts with the list")
    };
    assert_eq!(
        page.sessions
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>(),
        [CODEX]
    );

    // The admin switches Agents off but keeps the provider choice.
    ca.call(Req::NetworkSetScopes(v1::NetworkSetScopesRequest {
        device_id: pending.device_id.clone(),
        scopes: vec!["agents:codex".into()],
        role: String::new(),
    }))
    .await
    .unwrap();
    // The next change on A ends the open watch instead of reaching B.
    append_codex(&codex_file, "after the switch");
    let ended = tokio::time::timeout(Duration::from_secs(10), async {
        while let Some(ev) = watch.events.recv().await {
            assert!(
                !matches!(
                    ev,
                    v1::event::Ev::AgentEvent(v1::AgentEvent {
                        ev: Some(v1::agent_event::Ev::Message(_)),
                    })
                ),
                "a message crossed a withdrawn grant: {ev:?}"
            );
        }
        watch.finish().await
    })
    .await
    .expect("the watch ends");
    assert!(unauthorized(&ended), "{ended:?}");
    assert!(unauthorized(&sessions(&remote, "").await));
    assert!(unauthorized(&read(CODEX).await));

    // Ordinary Agent permission and network connectivity never imply Multica.
    let Resp::MulticaService(off) = remote
        .call(Req::MulticaService(v1::MulticaServiceRequest::default()))
        .await
        .unwrap()
    else {
        panic!("service")
    };
    assert!(!off.can_view && off.workspaces.is_empty() && !off.can_manage);
    let grants = vec![
        "multica.view".into(),
        "agents".into(),
        "agents:codex".into(),
    ];
    assert!(
        a.set_scopes(&pending.device_id, &grants, "").is_err(),
        "unchecked issuance is rejected"
    );
    ca.call(Req::NetworkSetScopes(v1::NetworkSetScopesRequest {
        device_id: pending.device_id.clone(),
        scopes: grants.clone(),
        role: String::new(),
    }))
    .await
    .unwrap();
    let Resp::MulticaService(off) = remote
        .call(Req::MulticaService(v1::MulticaServiceRequest::default()))
        .await
        .unwrap()
    else {
        panic!("service")
    };
    assert!(!off.can_view, "a grant does not turn on the host service");
    {
        let mut policy = a.policy().write().unwrap();
        policy.offer_multica = true;
        policy.multica_workspaces.insert("workspace-a".into());
    }
    let Resp::MulticaService(on) = remote
        .call(Req::MulticaService(v1::MulticaServiceRequest::default()))
        .await
        .unwrap()
    else {
        panic!("service")
    };
    assert!(on.can_view && !on.can_manage && !on.can_control);
    assert_eq!(on.workspaces, ["workspace-a"]);
    assert!(unauthorized(
        &remote
            .call(Req::MulticaService(v1::MulticaServiceRequest {
                action: 1,
                offered: true,
                workspaces: vec!["other".into()]
            }))
            .await
    ));
    assert!(unauthorized(
        &remote
            .call(Req::MulticaBrowse(v1::MulticaBrowseRequest {
                workspace_id: "not-shared".into(),
                ..Default::default()
            }))
            .await
    ));
    reserve_multica(&a, CODEX);
    assert!(sessions(&remote, "").await.unwrap().is_empty());
    assert!(unauthorized(&read(CODEX).await));
    a.policy().write().unwrap().offer_multica = false;
    let Resp::MulticaService(off) = remote
        .call(Req::MulticaService(v1::MulticaServiceRequest::default()))
        .await
        .unwrap()
    else {
        panic!("service")
    };
    assert!(!off.can_view && off.workspaces.is_empty());
    #[cfg(target_os = "macos")]
    {
        // Exercise the release command without covering the test machine.
        let release = Req::DeviceSetBlackout(v1::DeviceSetCoverRequest { on: false });
        assert!(unauthorized(&remote.call(release.clone()).await));
        a.set_scopes(&pending.device_id, &["locked.control".into()], "")
            .unwrap();
        a.policy().write().unwrap().allow_locked_control = false;
        assert!(unauthorized(&remote.call(release.clone()).await));
        a.policy().write().unwrap().allow_locked_control = true;
        assert!(matches!(remote.call(release).await.unwrap(), Resp::Ack(_)));
    }
    // The host can grant a different provider and terminal access using a
    // local device assignment, even though neither is in Bravo's roster.
    a.set_scopes(&pending.device_id, &[], "admin").unwrap();
    let Resp::Policy(mut owner_policy) = ca
        .call(Req::PolicyGet(v1::PolicyGetRequest {}))
        .await
        .unwrap()
    else {
        panic!("local policy")
    };
    owner_policy.service_grants = Some(v1::ServiceGrants {
        agents: Some(v1::GrantSet {
            all_devices: false,
            rules: vec![v1::DeviceGrant {
                keyboard: false,
                scope: "agents:claude".into(),
                device_ids: vec![b.device_id().to_hex()],
            }],
        }),
        terminals: Some(v1::GrantSet {
            all_devices: true,
            rules: vec![],
        }),
        network: None,
        ..Default::default()
    });
    let owner_request = Req::PolicySet(v1::PolicySetRequest {
        policy: Some(owner_policy),
        expected: None,
    });
    assert!(unauthorized(&remote.call(owner_request.clone()).await));
    assert!(matches!(
        ca.call(owner_request).await.unwrap(),
        Resp::Policy(_)
    ));
    assert_eq!(sessions(&remote, "claude").await.unwrap(), [CLAUDE]);
    assert!(unauthorized(&sessions(&remote, "codex").await));
    assert!(matches!(
        remote
            .call(Req::TerminalSessions(v1::TerminalSessionsRequest::default()))
            .await
            .unwrap(),
        Resp::TerminalSessions(_)
    ));

    let mode = |mode: &str| {
        Req::NetworkSetAccessMode(v1::NetworkSetAccessModeRequest { mode: mode.into() })
    };
    let Resp::NetworkStatus(advanced) = ca.call(mode("advanced")).await.unwrap() else {
        panic!("network mode")
    };
    assert_eq!(advanced.access_mode, "advanced");
    assert_eq!(advanced.members.len(), 2);
    b.shutdown().await;
    assert!(
        a.set_scopes_checked(&pending.device_id, &grants, "")
            .await
            .is_err(),
        "an offline active member blocks new-scope issuance"
    );
    assert!(
        ca.call(mode("basic")).await.is_err(),
        "an offline peer blocks the mode entry"
    );
    assert_eq!(a.network_status().access_mode, "advanced");
}

fn reserve_multica(daemon: &Daemon, session: &str) {
    use muster_store::multica::{NativeSession, Reservation, Task};
    let agent = daemon.agent().unwrap();
    let identity = agent.native_lineage(session).unwrap().remove(0);
    let device = daemon.device_id().to_string();
    daemon
        .store()
        .multica_reserve(&Reservation {
            task: Task {
                device: device.clone(),
                service: "test-service".into(),
                workspace: "test-workspace".into(),
                task: "test-task".into(),
            },
            run: "run-1".into(),
            role: "executor".into(),
            profile: "desktop".into(),
            generation: 1,
            native: NativeSession {
                device,
                provider: identity.provider,
                store: identity.store,
                session: identity.session,
            },
            canonical_cwd: agent.session(session).unwrap().cwd,
            requester: "local-test-owner".into(),
            operation: "reserve-1".into(),
            provider_request: "native-1".into(),
        })
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn multica_reservation_removes_catalog_search_and_child_access_and_ends_idle_watch() {
    let dir = tempfile::tempdir().unwrap();
    let parent = transcripts(dir.path());
    let child = "00000000-0000-0000-0000-000000000001";
    std::fs::write(parent.parent().unwrap().join(format!("rollout-child-{child}.jsonl")),
        format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{child}\",\"parent_thread_id\":\"{CODEX}\",\"cwd\":{}}}}}\n",serde_json::json!(dir.path()))).unwrap();
    let daemon = Daemon::start_with(
        config(dir.path(), None, "test-host"),
        std::sync::Arc::new(musterd::DefaultPlatform),
        None,
    )
    .await
    .unwrap();
    daemon.agent().unwrap().rescan().await;
    let local = client(&daemon).await;
    assert!(sessions(&local, "").await.unwrap().contains(&CODEX.into()));
    let mut watch = local
        .start(Req::AgentWatch(v1::AgentWatchRequest {
            session: CODEX.into(),
            ..Default::default()
        }))
        .await
        .unwrap();
    assert!(
        tokio::time::timeout(Duration::from_secs(5), watch.events.recv())
            .await
            .unwrap()
            .is_some()
    );
    // No provider event or message follows: the durable ownership revision must
    // end this already-open watch, including for the trusted local client.
    reserve_multica(&daemon, CODEX);
    let ended = tokio::time::timeout(Duration::from_secs(3), async {
        let mut invalidated = false;
        while let Some(event) = watch.events.recv().await {
            if let v1::event::Ev::AgentEvent(v1::AgentEvent {
                ev: Some(v1::agent_event::Ev::Unavailable(removed)),
            }) = event
            {
                invalidated |= removed.sessions.iter().any(|id| id == CODEX);
            }
        }
        assert!(
            invalidated,
            "the client must clear content before the stream ends"
        );
        watch.finish().await
    })
    .await
    .expect("ownership alone ends the watch");
    assert!(unauthorized(&ended), "{ended:?}");
    assert_eq!(sessions(&local, "").await.unwrap(), [CLAUDE]);
    for grouped in [false, true] {
        let Resp::AgentSessions(page) = local
            .call(Req::AgentList(v1::AgentListRequest {
                grouped,
                query: if grouped { "" } else { "hello" }.into(),
                ..Default::default()
            }))
            .await
            .unwrap()
        else {
            panic!("catalog response")
        };
        assert!(page.sessions.iter().all(|s| s.id != CODEX && s.id != child));
    }
    for id in [CODEX, child] {
        for request in [
            Req::AgentMessages(v1::AgentMessagesRequest {
                session: id.into(),
                ..Default::default()
            }),
            Req::AgentFiles(v1::AgentFilesRequest {
                session: id.into(),
                ..Default::default()
            }),
            Req::AgentFile(v1::AgentFileRequest {
                session: id.into(),
                path: "file.txt".into(),
                ..Default::default()
            }),
            Req::AgentGit(v1::AgentGitRequest {
                session: id.into(),
                ..Default::default()
            }),
            Req::AgentSend(v1::AgentSendRequest {
                session: id.into(),
                op_id: "denied".into(),
                text: "not sent".into(),
                ..Default::default()
            }),
            Req::AgentSendStatus(v1::AgentSendRequest {
                session: id.into(),
                ..Default::default()
            }),
            Req::AgentOrganize(v1::AgentOrganizeRequest {
                session: id.into(),
                ..Default::default()
            }),
            Req::AgentInspect(v1::AgentInspectRequest {
                session: id.into(),
                ..Default::default()
            }),
        ] {
            let result = local.call(request).await;
            assert!(unauthorized(&result), "{id}: {result:?}");
        }
    }
    // Sharing a directory and provider never transfers personal ownership.
    assert!(
        local
            .call(Req::AgentMessages(v1::AgentMessagesRequest {
                session: CLAUDE.into(),
                ..Default::default()
            }))
            .await
            .is_ok()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn catalog_watch_coalesces_changes_and_invalidates_ownership_immediately() {
    let dir = tempfile::tempdir().unwrap();
    transcripts(dir.path());
    let daemon = Daemon::start_with(
        config(dir.path(), None, "test-host"),
        std::sync::Arc::new(musterd::DefaultPlatform),
        None,
    )
    .await
    .unwrap();
    let agent = daemon.agent().unwrap();
    let rename = |title: &str| {
        std::fs::write(
            dir.path().join("codex/session_index.jsonl"),
            format!(r#"{{"id":"{CODEX}","thread_name":"{title}"}}"#),
        )
        .unwrap();
    };
    rename("Initial");
    agent.rescan().await;
    let local = client(&daemon).await;
    let mut watch = local
        .start(Req::AgentWatch(v1::AgentWatchRequest {
            catalog_only: true,
            grouped: true,
            provider_pages: true,
            ..Default::default()
        }))
        .await
        .unwrap();
    let has_title = |page: v1::AgentSessionPage, title: &str| {
        page.sessions
            .iter()
            .any(|s| s.id == CODEX && s.title == title)
    };
    assert!(has_title(
        watch_page(&mut watch, Duration::from_secs(7)).await,
        "Initial"
    ));
    rename("Intermediate");
    agent.rescan().await;
    rename("Latest");
    agent.rescan().await;
    assert!(
        tokio::time::timeout(Duration::from_millis(600), watch.events.recv())
            .await
            .is_err()
    );
    assert!(has_title(
        watch_page(&mut watch, Duration::from_secs(7)).await,
        "Latest"
    ));

    // A burst returning to the published page should produce no delivery.
    rename("Transient");
    agent.rescan().await;
    rename("Latest");
    agent.rescan().await;
    assert!(
        tokio::time::timeout(Duration::from_secs(6), watch.events.recv())
            .await
            .is_err()
    );

    rename("Pending");
    agent.rescan().await;
    reserve_multica(&daemon, CODEX);
    let event = tokio::time::timeout(Duration::from_secs(2), watch.events.recv())
        .await
        .unwrap();
    assert!(
        matches!(event, Some(v1::event::Ev::AgentEvent(v1::AgentEvent {
        ev: Some(v1::agent_event::Ev::Unavailable(removed)),
    })) if removed.sessions.iter().any(|id| id == CODEX))
    );
    assert!(
        watch_page(&mut watch, Duration::from_secs(2))
            .await
            .sessions
            .iter()
            .all(|s| s.id != CODEX)
    );
    watch.cancel().await;
    daemon.shutdown().await;
}

#[test]
fn side_chat_rpc_keeps_children_under_their_parent_and_ended_ones_refuse_every_send() {
    // Match the packaged daemon runtime; its debug dispatch future needs this stack.
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(8 << 20)
        .enable_all()
        .build()
        .unwrap()
        .block_on(Box::pin(side_chat_rpc()));
}
async fn side_chat_rpc() {
    use v1::agent_side_question_request::Action;
    let dir = tempfile::tempdir().unwrap();
    transcripts(dir.path());
    let daemon = Daemon::start_with(
        config(dir.path(), None, "side-host"),
        std::sync::Arc::new(musterd::DefaultPlatform),
        None,
    )
    .await
    .unwrap();
    let agent = daemon.agent().unwrap();
    agent.rescan().await;
    // New clients resume an exited session only on a host that says so.
    assert!(
        daemon
            .device_info()
            .services
            .iter()
            .any(|s| s == muster_proto::AGENT_SEND_EXITED)
    );
    let local = client(&daemon).await;
    let operation = |s: &str, act: Action, op: &str, question: &str| {
        Req::AgentSideQuestion(v1::AgentSideQuestionRequest {
            session: s.into(),
            action: act as i32,
            op_id: op.into(),
            question: question.into(),
        })
    };
    for parent in [CODEX, CLAUDE] {
        let create = operation(parent, Action::Create, &format!("create-{parent}"), "");
        let Resp::AgentSideAnswer(child) = local.call(create.clone()).await.unwrap() else {
            panic!("no child")
        };
        let child = child.session.unwrap();
        let Resp::AgentSideAnswer(replay) = local.call(create).await.unwrap() else {
            panic!("no receipt")
        };
        assert_eq!(replay.session.unwrap().id, child.id);
        assert_eq!(child.parent_session_id, parent);
        assert!(
            agent
                .session(parent)
                .unwrap()
                .subsessions
                .iter()
                .any(|s| s.id == child.id)
        );
        // A side chat is reached through its parent, never the list (ADR 0007).
        let listed = sessions(&local, &child.provider).await.unwrap();
        assert!(listed.iter().any(|id| id == parent) && !listed.contains(&child.id));
        let Resp::AgentSideAnswer(ended) = local
            .call(operation(
                &child.id,
                Action::End,
                &format!("end-{parent}"),
                "",
            ))
            .await
            .unwrap()
        else {
            panic!("not ended")
        };
        assert!(ended.session.unwrap().read_only);
        let Resp::OpResult(rejected) = local
            .call(operation(
                &child.id,
                Action::Ask,
                &format!("late-{parent}"),
                "late",
            ))
            .await
            .unwrap()
        else {
            panic!("accepted ended side question")
        };
        assert_eq!(rejected.status(), v1::op_result::Status::Rejected);
        let main_send = local
            .call(Req::AgentSend(v1::AgentSendRequest {
                session: child.id.clone(),
                text: "late".into(),
                op_id: format!("legacy-{parent}"),
                ..Default::default()
            }))
            .await;
        assert!(matches!(main_send, Err(muster_rpc::Error::Remote { .. })));
        let Resp::AgentMessages(history) = local
            .call(Req::AgentMessages(v1::AgentMessagesRequest {
                session: child.id,
                ..Default::default()
            }))
            .await
            .unwrap()
        else {
            panic!("no history")
        };
        assert!(history.messages.is_empty());
    }
    daemon.shutdown().await;
}
