//! Independent local and phone RPC connections to one deterministic CLI host.
#![cfg(unix)]
use muster_core::{Author, DeviceKind, DeviceRecord, HwSigner, Role, Scope, SoftSigner};
use muster_proto::v1::{self, agent_event::Ev, request::Req, response::Resp};
use muster_rpc::{Client, Principal};
use musterd::{Daemon, DaemonConfig, DefaultPlatform};
use std::{path::PathBuf, sync::Arc, time::Duration};

fn viewer(daemon: &Arc<Daemon>, principal: Principal) -> Client {
    let (a, b) = tokio::io::duplex(1024 * 1024);
    tokio::spawn(muster_rpc::serve(
        b,
        principal,
        Arc::new(musterd::MusterHandler::new(Arc::downgrade(daemon))),
    ));
    Client::new(a)
}
async fn card(watch: &mut muster_rpc::Call) -> v1::PendingInteraction {
    while let Some(event) = watch.events.recv().await {
        if let v1::event::Ev::AgentEvent(frame) = event
            && let Some(Ev::Interaction(card)) = frame.ev
        {
            return card;
        }
    }
    panic!("watch ended before the pending question")
}
#[test]
fn paired_viewers_keep_a_single_writer_and_exchange_only_the_selected_draft() {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(3)
        .thread_stack_size(8 << 20)
        .enable_all()
        .build()
        .unwrap()
        .block_on(async {
            tokio::time::timeout(Duration::from_secs(30), Box::pin(run()))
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
        Arc::new(DefaultPlatform),
        Some(Arc::new(SoftSigner::generate())),
    )
    .await
    .unwrap();
    let phone = SoftSigner::generate();
    let member = SoftSigner::generate();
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
        for (signer, role) in [(&phone, Role::Admin), (&member, Role::Member)] {
            let mut record = DeviceRecord::new(signer.public_key(), "viewer", DeviceKind::Phone);
            record.role = role;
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
    }
    let source = host.agent().unwrap().cli_source().unwrap();
    let session = source
        .create(
            dir.path().to_str().unwrap(),
            "codex",
            "create",
            &Default::default(),
        )
        .await
        .unwrap();
    let a = viewer(&host, Principal::Local);
    let b = viewer(&host, Principal::Remote(phone.public_key().device_id()));
    let c = viewer(&host, Principal::Remote(member.public_key().device_id()));
    let transfer = |save: bool| {
        Req::AgentHandoff(v1::AgentHandoffRequest {
            session: session.clone(),
            provider: "codex-cli".into(),
            peer: if save {
                phone.public_key().device_id()
            } else {
                host.device_id()
            }
            .to_hex(),
            save: save.then(|| v1::AgentHandoff {
                text: "unsent fixture".into(),
                anchor: String::new(),
            }),
        })
    };
    a.call(transfer(true)).await.unwrap();
    assert!(c.call(transfer(false)).await.is_err());
    let Resp::AgentHandoff(received) = b.call(transfer(false)).await.unwrap() else {
        panic!()
    };
    assert_eq!(received.text, "unsent fixture");
    assert!(b.call(transfer(false)).await.is_err());
    let watch = || {
        Req::AgentWatch(v1::AgentWatchRequest {
            session: session.clone(),
            ..Default::default()
        })
    };
    let mut first = a.start(watch()).await.unwrap();
    let send = Req::AgentSend(v1::AgentSendRequest {
        session: session.clone(),
        op_id: "first".into(),
        text: "question".into(),
        ..Default::default()
    });
    let reply = a.call(send).await.unwrap();
    assert!(
        matches!(&reply,Resp::OpResult(r) if r.status==0),
        "{reply:?}"
    );
    let prompt = card(&mut first).await;
    // The next viewer subscribes before the previous one goes away.
    // Every hop must rehydrate the very same request, never a new turn.
    for viewer in [&b, &a].into_iter().cycle().take(30) {
        let mut next = viewer.start(watch()).await.unwrap();
        assert_eq!(card(&mut next).await, prompt);
        first.cancel().await;
        first = next;
    }
    let mut second = b.start(watch()).await.unwrap();
    assert_eq!(card(&mut second).await, prompt);
    first.cancel().await;
    let answer = |op: &str| {
        Req::AgentRespond(v1::AgentRespondRequest {
            session: session.clone(),
            op_id: op.into(),
            interaction: prompt.id.clone(),
            answers: vec![v1::QuestionAnswer {
                question_id: prompt.questions[0].id.clone(),
                option_ids: vec!["0".into()],
                text: String::new(),
            }],
            ..Default::default()
        })
    };
    let outcome = b.call(answer("answer")).await.unwrap();
    assert!(
        matches!(&outcome,Resp::OpResult(r) if r.status==0),
        "{outcome:?}"
    );
    assert!(!matches!(a.call(answer("late")).await,Ok(Resp::OpResult(r)) if r.status==0));
    loop {
        let ev = second
            .events
            .recv()
            .await
            .expect("the second viewer receives the resolution");
        if let v1::event::Ev::AgentEvent(frame) = ev
            && matches!(frame.ev, Some(Ev::InteractionResolved(_)))
        {
            break;
        }
    }
    let history = || {
        Req::AgentMessages(v1::AgentMessagesRequest {
            session: session.clone(),
            ..Default::default()
        })
    };
    loop {
        let Resp::AgentMessages(rows) = a.call(history()).await.unwrap() else {
            panic!()
        };
        if rows.messages.iter().any(|m| m.text.contains("Verified")) {
            assert_eq!(rows.messages.iter().filter(|m| m.role == "user").count(), 1);
            assert!(
                !rows
                    .messages
                    .iter()
                    .any(|m| m.text.contains("unsent fixture"))
            );
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    second.cancel().await;
    host.shutdown().await;
}
