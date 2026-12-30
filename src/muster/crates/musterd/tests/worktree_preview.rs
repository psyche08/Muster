//! Read session files and a commit through the actual local transport using
//! disposable worktrees, a synthetic transcript and an independent signer.
use std::{fs, process::Command, sync::Arc, time::Duration};

use muster_core::SoftSigner;
use muster_proto::v1::{self, request::Req, response::Resp};
use muster_rpc::Client;
use musterd::{Daemon, DaemonConfig, DefaultPlatform};
use serde_json::json;

fn workspace(tree: &std::path::Path, marker: &str) {
    fs::create_dir_all(tree.join("src")).unwrap();
    fs::write(tree.join("src/example.txt"), format!("{marker} text\n")).unwrap();
    for args in [
        vec!["init", "-q"],
        vec!["add", "src/example.txt"],
        vec!["commit", "-qm", marker],
    ] {
        assert!(
            Command::new("git")
                .args([
                    "-c",
                    "user.name=Example",
                    "-c",
                    "user.email=example@example.invalid",
                    "-c",
                    "commit.gpgsign=false",
                    "-c",
                    "core.hooksPath=.unused-hooks"
                ])
                .args(args)
                .current_dir(tree)
                .status()
                .unwrap()
                .success()
        );
    }
}

#[tokio::test]
async fn session_tree_and_git_preview_over_local_rpc() {
    let dir = tempfile::tempdir().unwrap();
    let tree = dir.path().join("example repo");
    workspace(&tree, "sample");
    let codex = dir.path().join("codex");
    let day = codex.join("sessions/2026/01/01");
    fs::create_dir_all(&day).unwrap();
    let id = "4055d1b1-b7b0-4537-9484-742bc60aa33a";
    let records = [
        json!({"type":"session_meta","payload":{"id":id,"cwd":tree}}),
        json!({"type":"turn_context","payload":{}}),
        json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Example"}]}}),
    ];
    fs::write(
        day.join(format!("rollout-2026-01-01T00-00-00-{id}.jsonl")),
        records
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
            + "\n",
    )
    .unwrap();

    let mut config = DaemonConfig::new(dir.path().join("node"));
    config.bind = "127.0.0.1:0".parse().unwrap();
    // Owner startup includes real credential cleanup on macOS. This test
    // needs one private local RPC connection and no owner integrations.
    config.listen = false;
    config.cloud = false;
    config.terminal = None;
    config.agent = Some(muster_agent::AgentConfig {
        cli_runtime: Some(
            muster_agent::cli::runtime::NativeRuntime::with_programs(
                &dir.path().join("cli"),
                ["codex", "claude"]
                    .into_iter()
                    .map(|agent| (agent.into(), std::env::current_exe().unwrap()))
                    .collect(),
            )
            .unwrap(),
        ),
        codex_home: Some(codex),
        claude_home: None,
        claude_desktop: None,
        deepseek_home: None,
        orca: Default::default(),
        ..Default::default()
    });
    let socket = config.socket_path();
    let daemon = Daemon::start_with(
        config,
        Arc::new(DefaultPlatform),
        Some(Arc::new(SoftSigner::generate())),
    )
    .await
    .unwrap();
    let listener = muster_local::Listener::bind(&socket).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).unwrap();
    }
    let (stream, (peer, _)) =
        tokio::try_join!(muster_local::connect(&socket), listener.accept()).unwrap();
    drop(listener);
    tokio::spawn(muster_rpc::serve(
        peer,
        muster_rpc::Principal::Local,
        Arc::new(musterd::MusterHandler::new(Arc::downgrade(&daemon))),
    ));
    let client = Client::new(stream);
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let Resp::AgentSessions(page) = client
                .call(Req::AgentList(v1::AgentListRequest::default()))
                .await
                .unwrap()
            else {
                panic!("expected catalog")
            };
            if page.sessions.iter().any(|session| session.id == id) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("synthetic session discovery");
    let source = daemon.agent().unwrap().cli_source().unwrap();
    let mut sessions = vec![(id.to_owned(), "sample")];
    for provider in ["codex", "claude"] {
        let root = dir.path().join(format!("{provider} repo"));
        workspace(&root, provider);
        let session = source
            .create(
                root.to_str().unwrap(),
                provider,
                &format!("create-{provider}"),
                &Default::default(),
            )
            .await
            .unwrap();
        sessions.push((session, provider));
    }
    // All three sessions have the same relative path in different roots.
    for (session, marker) in sessions {
        check_previews(&client, &session, marker).await;
    }
    daemon.shutdown().await;
}

async fn check_previews(client: &Client, id: &str, marker: &str) {
    let Resp::FileList(list) = client
        .call(Req::AgentFiles(v1::AgentFilesRequest {
            session: id.into(),
            path: "src".into(),
        }))
        .await
        .unwrap()
    else {
        panic!("expected file list")
    };
    assert_eq!(list.entries[0].name, "example.txt");
    let Resp::FileContent(read) = client
        .call(Req::AgentFile(v1::AgentFileRequest {
            session: id.into(),
            path: "src/example.txt".into(),
            max_bytes: marker.len() as u64,
        }))
        .await
        .unwrap()
    else {
        panic!("expected file")
    };
    assert_eq!(read.content, marker.as_bytes());
    assert!(read.truncated);
    let Resp::GitLog(log) = client
        .call(Req::AgentGit(v1::AgentGitRequest {
            session: id.into(),
            limit: 1,
            ..Default::default()
        }))
        .await
        .unwrap()
    else {
        panic!("expected log")
    };
    assert_eq!(log.commits[0].subject, marker);
    let Resp::GitLog(diff) = client
        .call(Req::AgentGit(v1::AgentGitRequest {
            session: id.into(),
            diff_commit: log.commits[0].hash.clone(),
            ..Default::default()
        }))
        .await
        .unwrap()
    else {
        panic!("expected patch")
    };
    assert!(diff.diff.contains(&format!("+{marker} text")));
}
