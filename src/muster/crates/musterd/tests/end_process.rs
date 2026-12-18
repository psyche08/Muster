//! End process over RPC (ADR 0008) on Muster's own CLI children, played by
//! the deterministic native-CLI fixture. A paired phone ends them on a
//! locked Mac with no Locked Use operation: End drives no window. Only the
//! fixture children this test starts are ever signalled.
#![cfg(unix)]
use muster_agent::cli::{Action, Source};
use muster_core::{Author, DeviceKind, DeviceRecord, HwSigner, Scope, SoftSigner};
use muster_proto::v1::{
    self, agent_organize_request::Action as Organize, error::Code, op_result::Status, request::Req,
    response::Resp,
};
use muster_rpc::{Client, Principal};
use musterd::{Daemon, DaemonConfig};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Locked;
impl muster_platform::Platform for Locked {
    fn locked(&self) -> bool {
        true
    }
}

fn end(session: &str, op: &str) -> Req {
    Req::AgentEndProcess(v1::AgentEndProcessRequest {
        op_id: op.into(),
        session: session.into(),
    })
}

fn archive(session: &str, op: &str) -> Req {
    Req::AgentOrganize(v1::AgentOrganizeRequest {
        op_id: op.into(),
        session: session.into(),
        action: Organize::Archive as i32,
        ..Default::default()
    })
}

/// The pid each fixture child logged as it started, oldest first.
fn pids(cwd: &Path) -> Vec<i32> {
    std::fs::read_to_string(cwd.join("provider-requests.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok()?["pid"].as_i64())
        .map(|pid| pid as i32)
        .collect()
}

/// The one child serving the session in `cwd` that has started since
/// `before` children had.
fn started(cwd: &Path, before: usize) -> i32 {
    let pids = pids(cwd);
    assert_eq!(pids.len(), before + 1, "one new child: {pids:?}");
    pids[before]
}

/// Whether a child this test started is still there.
fn alive(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Whether a child this test started is gone within moments.
async fn gone(pid: i32) -> bool {
    let deadline = Instant::now() + Duration::from_secs(3);
    while alive(pid) {
        if Instant::now() > deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    true
}

async fn op_result(client: &Client, request: Req) -> v1::OpResult {
    match client.call(request).await {
        Ok(Resp::OpResult(result)) => result,
        other => panic!("an OpResult: {other:?}"),
    }
}

/// Refreshes session `key` until it waits on a prompt.
async fn prompt(source: &Source, key: &str) -> v1::PendingInteraction {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        source.refresh(key).await.unwrap();
        if let Some(prompt) = source.pending(key).first() {
            return prompt.clone();
        }
        assert!(Instant::now() < deadline, "no prompt arrived");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Discovers sessions until `key` offers End process: its child is live
/// and idle.
async fn endable(source: &Source, key: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        source.discover().await.unwrap();
        if source.session(key).unwrap().process_endable {
            return;
        }
        assert!(Instant::now() < deadline, "the session never went idle");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// The daemon future is sized for the 8 MiB runtime thread in `main.rs`.
#[test]
fn a_phone_ends_an_idle_cli_child_once_per_operation_and_archive_ends_only_an_idle_one() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .thread_stack_size(8 << 20)
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(60), Box::pin(run()))
                .await
                .unwrap()
        });
}

async fn run() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = DaemonConfig::new(dir.path().join("node"));
    config.bind = "127.0.0.1:0".parse().unwrap();
    config.listen = false;
    config.cloud = false;
    config.terminal = None;
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../muster-agent/tests/fixtures/native-cli.py");
    config.agent = Some(muster_agent::AgentConfig {
        cli_runtime: Some(
            muster_agent::cli::runtime::NativeRuntime::with_programs(
                &dir.path().join("cli"),
                [("codex".into(), fixture)].into(),
            )
            .unwrap(),
        ),
        codex_home: None,
        claude_home: None,
        claude_desktop: None,
        deepseek_home: None,
        orca: Default::default(),
        ..Default::default()
    });
    let host = Daemon::start_with(
        config,
        Arc::new(Locked),
        Some(Arc::new(SoftSigner::generate())),
    )
    .await
    .unwrap();
    let phone = SoftSigner::generate();
    {
        let mut roster = host.roster().write().unwrap();
        let genesis = Author {
            roster: &roster,
            signer: &**host.signer(),
        }
        .genesis(
            "test",
            ("192.168.14.0".parse().unwrap(), 24),
            host.own_record(),
        )
        .unwrap();
        roster.insert(genesis).unwrap();
        let mut record = DeviceRecord::new(phone.public_key(), "phone", DeviceKind::Phone);
        record
            .scopes
            .extend([Scope::Agents, Scope::AgentProvider("codex-cli".into())]);
        let entry = Author {
            roster: &roster,
            signer: &**host.signer(),
        }
        .add(record)
        .unwrap();
        roster.insert(entry).unwrap();
    }
    // The Mac's own policy still decides whether a locked Mac takes control.
    host.policy().write().unwrap().allow_locked_control = true;
    let (a, b) = tokio::io::duplex(1024 * 1024);
    tokio::spawn(muster_rpc::serve(
        b,
        Principal::Remote(phone.public_key().device_id()),
        Arc::new(musterd::MusterHandler::new(Arc::downgrade(&host))),
    ));
    let client = Client::new(a);
    let agent = host.agent().unwrap().clone();
    let source = agent.cli_source().unwrap().clone();
    let (idle_cwd, busy_cwd, owned_cwd) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    let create = |cwd: &Path, op: &str| {
        let (source, cwd, op) = (
            source.clone(),
            cwd.to_str().unwrap().to_owned(),
            op.to_owned(),
        );
        async move {
            source
                .create(&cwd, "codex", &op, &Default::default())
                .await
                .unwrap()
        }
    };
    let idle = create(idle_cwd.path(), "create-idle").await;
    let busy = create(busy_cwd.path(), "create-busy").await;
    let owned = create(owned_cwd.path(), "create-owned").await;

    // A finished turn leaves its child idle; End stops it and says so.
    source
        .operation(&idle, "send-idle", Action::Send("hello".into()))
        .await
        .unwrap();
    let approval = prompt(&source, &idle).await;
    source
        .operation(
            &idle,
            "approve-idle",
            Action::Respond {
                interaction: approval.id,
                option: "Allow once".into(),
            },
        )
        .await
        .unwrap();
    endable(&source, &idle).await;
    let first = started(idle_cwd.path(), 0);
    let ended = op_result(&client, end(&idle, "end-1")).await;
    assert_eq!(
        (ended.status(), ended.result_id.as_str()),
        (Status::Applied, "stopped"),
        "{ended:?}"
    );
    assert!(gone(first).await, "the idle child outlived End");
    assert!(!agent.session(&idle).unwrap().process_endable);

    // The same operation again answers from the ledger and stops nothing,
    // not even a child that has started since.
    source.model_options(&idle, None).await.unwrap();
    let second = started(idle_cwd.path(), 1);
    let repeated = op_result(&client, end(&idle, "end-1")).await;
    assert_eq!(
        (repeated.status(), repeated.result_id.as_str()),
        (Status::Duplicate, "stopped"),
        "{repeated:?}"
    );
    assert!(alive(second), "a repeated End stopped a second child");
    // A new operation does, and one more finds nothing and starts nothing.
    let ended = op_result(&client, end(&idle, "end-2")).await;
    assert_eq!(
        (ended.status(), ended.result_id.as_str()),
        (Status::Applied, "stopped")
    );
    assert!(gone(second).await, "the model read's child outlived End");
    let nothing = op_result(&client, end(&idle, "end-3")).await;
    assert_eq!(
        (nothing.status(), nothing.result_id.as_str()),
        (Status::Applied, "not_running")
    );
    assert_eq!(pids(idle_cwd.path()).len(), 2, "End started a child");
    // Without an op_id nothing is ledgered or run.
    match client.call(end(&idle, "")).await {
        Err(muster_rpc::Error::Remote { code, message, .. }) => {
            assert_eq!(code, Code::Invalid, "{message}")
        }
        other => panic!("End needs an op_id: {other:?}"),
    }

    // A turn waiting on its prompt keeps its child.
    source
        .operation(&busy, "send-busy", Action::Send("hello".into()))
        .await
        .unwrap();
    prompt(&source, &busy).await;
    let busy_pid = started(busy_cwd.path(), 0);
    let refused = op_result(&client, end(&busy, "end-busy")).await;
    assert_eq!(refused.status(), Status::Rejected, "{refused:?}");
    assert!(refused.message.contains("answer its prompt"), "{refused:?}");
    assert!(alive(busy_pid), "End stopped a busy child");

    // A session a Multica task owns is refused before End and its ledger.
    source.model_options(&owned, None).await.unwrap();
    let owned_pid = started(owned_cwd.path(), 0);
    reserve_multica(&host, &owned, owned_cwd.path());
    match client.call(end(&owned, "end-owned")).await {
        Err(muster_rpc::Error::Remote { code, message, .. }) => {
            assert_eq!(code, Code::Unauthorized, "{message}")
        }
        other => panic!("a Multica task's session is not the phone's to end: {other:?}"),
    }
    assert!(alive(owned_pid), "End stopped a Multica task's child");
    assert_eq!(host.store().ledger().status("end-owned").unwrap(), None);

    // Archive in Muster (ADR 0004) ends an idle child and leaves a busy
    // one, whose next activity brings the session back.
    let archived = op_result(&client, archive(&busy, "archive-busy")).await;
    assert_eq!(archived.status(), Status::Applied, "{archived:?}");
    assert!(alive(busy_pid), "Archive stopped a busy child");
    source.model_options(&idle, None).await.unwrap();
    let third = started(idle_cwd.path(), 2);
    let archived = op_result(&client, archive(&idle, "archive-idle")).await;
    assert_eq!(archived.status(), Status::Applied, "{archived:?}");
    assert!(
        gone(third).await,
        "the archived session's idle child outlived it"
    );
    assert!(!agent.list(None, 0).iter().any(|s| s.id == idle));
    host.shutdown().await;
}

/// Gives session `id` to a Multica task, as its reservation would.
fn reserve_multica(daemon: &Daemon, id: &str, cwd: &Path) {
    use muster_store::multica::{NativeSession, Reservation, Task};
    let device = daemon.device_id().to_string();
    let native = match daemon.agent().unwrap().native_lineage(id).unwrap().first() {
        Some(identity) => NativeSession {
            device: device.clone(),
            provider: identity.provider.clone(),
            store: identity.store.clone(),
            session: identity.session.clone(),
        },
        // A CLI child has no provider store of its own: its id stands.
        None => NativeSession {
            device: device.clone(),
            provider: "codex-cli".into(),
            store: "muster-cli".into(),
            session: id.into(),
        },
    };
    daemon
        .store()
        .multica_reserve(&Reservation {
            task: Task {
                device,
                service: "test-service".into(),
                workspace: "test-workspace".into(),
                task: "test-task".into(),
            },
            run: "run-1".into(),
            role: "executor".into(),
            profile: "desktop".into(),
            generation: 1,
            native,
            canonical_cwd: cwd.to_str().unwrap().into(),
            requester: "local-test-owner".into(),
            operation: "reserve-1".into(),
            provider_request: "native-1".into(),
        })
        .unwrap();
}
