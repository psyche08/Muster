//! The service over real transcript directories: discovery, paging, and
//! change push while a file grows.

use std::io::Write;
use std::time::{Duration, Instant};

use muster_agent::{AgentConfig, AgentService, Event};

#[tokio::test]
async fn claude_navigation_remains_uuid_only_across_renames_and_duplicate_titles() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("claude");
    let project = home.join("projects/repo");
    let registry = dir.path().join("desktop");
    let user = registry.join("org/user");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&user).unwrap();
    let target = "11111111-1111-4111-8111-111111111111";
    let other = "22222222-2222-4222-8222-222222222222";
    let title = "Example client review";
    for id in [target, other] {
        std::fs::write(
            project.join(format!("{id}.jsonl")),
            format!(
                "{{\"type\":\"custom-title\",\"customTitle\":\"{title}\",\"sessionId\":\"{id}\"}}\n"
            ),
        )
        .unwrap();
    }
    let entry = |id: &str, name: &str, archived: bool| {
        std::fs::write(
            user.join(format!("local_{id}.json")),
            serde_json::json!({
                "cliSessionId": id, "title": name, "isArchived": archived
            })
            .to_string(),
        )
        .unwrap();
    };
    entry(target, title, false);
    entry(other, "Side chat", false);
    std::fs::write(user.join("scheduled-tasks.json"), "{\"scheduledTasks\":[]}").unwrap();
    let service = AgentService::start(AgentConfig {
        codex_home: None,
        claude_home: Some(home),
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: Some(registry.clone()),
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..AgentConfig::default()
    });
    service.rescan().await;
    assert!(service.native_session_by_title("claude", title).is_none());
    assert_eq!(
        service.native_navigation_title(target),
        Some((String::new(), false))
    );
    assert_eq!(
        service.native_navigation_title(other),
        Some((String::new(), false))
    );
    assert_eq!(
        muster_agent::claude_identity::desktop_for_cli(&registry, target),
        Some(format!("local_{target}"))
    );
    entry(other, title, false);
    assert_eq!(
        muster_agent::claude_identity::desktop_for_cli(&registry, target),
        Some(format!("local_{target}"))
    );
    assert_eq!(
        service.native_navigation_title(target),
        Some((String::new(), false))
    );
    entry(other, title, true);
    assert_eq!(
        service.native_navigation_title(target),
        Some((String::new(), false))
    );
    // A partial registry read must never re-enable title navigation.
    std::fs::write(
        user.join("local_33333333-3333-4333-8333-333333333333.json"),
        "{",
    )
    .unwrap();
    assert_eq!(
        service.native_navigation_title(target),
        Some((String::new(), false))
    );
}

fn codex_service(home: &std::path::Path) -> std::sync::Arc<AgentService> {
    AgentService::start(AgentConfig {
        codex_home: Some(home.into()),
        claude_home: None,
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..AgentConfig::default()
    })
}

/// Codex Desktop opens a side conversation by forking the thread and
/// attaching the fork to it; the fork carries its parent's name. It has no
/// row in the app's list, so it must not make the parent's row unnameable
/// (ADR 0020): every action that selects the session by its row was refused.
#[tokio::test]
async fn a_codex_side_chat_sharing_its_parents_name_leaves_the_parent_nameable() {
    let dir = tempfile::tempdir().unwrap();
    let parent = "01a2646d-2d35-7413-9dfe-dbd43726d597";
    let side = "01a264d1-3cd2-7351-a45f-ec93f59a09a7";
    let title = "Add a serial console to the device";
    // Paginated threads live in the registry, as on the device.
    let state = rusqlite::Connection::open(dir.path().join("state_5.sqlite")).unwrap();
    state
        .execute_batch(
            "CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,updated_at INTEGER,source TEXT,\
             thread_source TEXT,originator TEXT,history_mode TEXT,\
             attached_thread_parent_id TEXT,archived INTEGER);",
        )
        .unwrap();
    for (id, attached) in [(parent, None), (side, Some(parent))] {
        state
            .execute(
                "INSERT INTO threads VALUES(?1,'',  '/workspace/example',10,'vscode','user',\
                 'Codex Desktop','paginated',?2,0)",
                rusqlite::params![id, attached],
            )
            .unwrap();
    }
    rusqlite::Connection::open(dir.path().join("thread_history_1.sqlite"))
        .unwrap()
        .execute_batch(
            "CREATE TABLE thread_items(thread_id TEXT,turn_id TEXT,item_id TEXT,item_json TEXT,\
             created_at_ms INTEGER,rollout_ordinal INTEGER,item_type TEXT);",
        )
        .unwrap();
    std::fs::write(
        dir.path().join("session_index.jsonl"),
        format!(
            "{{\"id\":\"{parent}\",\"thread_name\":\"{title}\"}}\n\
             {{\"id\":\"{side}\",\"thread_name\":\"{title}\"}}\n"
        ),
    )
    .unwrap();
    let service = codex_service(dir.path());
    service.rescan().await;
    assert_eq!(service.session(side).unwrap().relationship, "sidechat");
    assert_eq!(
        service.native_navigation_title(parent),
        Some((title.into(), true))
    );
    assert_eq!(
        service.codex_session_by_title(title).as_deref(),
        Some(parent)
    );
    // The side chat has no row a title could find.
    assert_eq!(
        service.native_navigation_title(side),
        Some((title.into(), false))
    );
}

/// The same for a side chat known only by its rollout, whose head says it
/// is attached. A plain fork is a session with a row of its own: sharing a
/// name with it still leaves the title ambiguous.
#[tokio::test]
async fn only_an_attached_codex_fork_leaves_its_parents_title_unique() {
    let dir = tempfile::tempdir().unwrap();
    let day = dir.path().join("sessions/2026/12/11");
    std::fs::create_dir_all(&day).unwrap();
    let parent = "01a2646d-2d35-7413-9dfe-dbd43726d597";
    let side = "01a264d1-3cd2-7351-a45f-ec93f59a09a7";
    let fork = "01a264d1-3cd2-7351-a45f-ec93f59a09a8";
    let title = "Add a serial console to the device";
    let rollout = |id: &str, meta: serde_json::Value| {
        let mut payload = serde_json::json!({"id": id});
        payload.as_object_mut().unwrap().extend(
            meta.as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        std::fs::write(
            day.join(format!("rollout-2026-12-11T12-00-00-{id}.jsonl")),
            format!(
                "{}\n",
                serde_json::json!({"type":"session_meta","payload":payload})
            ),
        )
        .unwrap();
    };
    rollout(parent, serde_json::json!({}));
    rollout(
        side,
        serde_json::json!({"forked_from_id": parent, "attached_thread": true}),
    );
    let index = |ids: &[&str]| {
        std::fs::write(
            dir.path().join("session_index.jsonl"),
            ids.iter()
                .map(|id| format!("{{\"id\":\"{id}\",\"thread_name\":\"{title}\"}}\n"))
                .collect::<String>(),
        )
        .unwrap();
    };
    index(&[parent, side]);
    let service = codex_service(dir.path());
    service.rescan().await;
    assert_eq!(service.session(side).unwrap().relationship, "sidechat");
    assert_eq!(
        service.native_navigation_title(parent),
        Some((title.into(), true))
    );

    rollout(fork, serde_json::json!({"forked_from_id": parent}));
    index(&[parent, side, fork]);
    service.rescan().await;
    assert_eq!(
        service.native_navigation_title(parent),
        Some((title.into(), false))
    );
    assert!(service.codex_session_by_title(title).is_none());
}

#[tokio::test]
async fn native_codex_title_must_identify_one_session_even_when_another_is_newer() {
    let dir = tempfile::tempdir().unwrap();
    let day = dir.path().join("sessions/2026/09/28");
    std::fs::create_dir_all(&day).unwrap();
    let target = "01a0e659-2de9-7f63-b80b-3b53fc7754e0";
    let other = "01a0e659-2de9-7f63-b80b-3b53fc7754e1";
    for (index, id) in [target, other].iter().enumerate() {
        let path = day.join(format!("rollout-2026-09-28T12-00-00-{id}.jsonl"));
        std::fs::write(
            &path,
            format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\"}}}}\n"),
        )
        .unwrap();
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(std::fs::FileTimes::new().set_modified(
                std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(100 + index as u64),
            ))
            .unwrap();
    }
    let index_path = dir.path().join("session_index.jsonl");
    let index = |other_title: &str| {
        std::fs::write(
            &index_path,
            format!(
                "{{\"id\":\"{target}\",\"thread_name\":\"Locked Use Test\"}}\n\
                 {{\"id\":\"{other}\",\"thread_name\":\"{other_title}\"}}\n"
            ),
        )
        .unwrap();
    };
    index("Another Task");
    let service = AgentService::start(AgentConfig {
        codex_home: Some(dir.path().into()),
        claude_home: None,
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..AgentConfig::default()
    });
    service.rescan().await;
    assert_eq!(
        service.codex_session_by_title("Locked Use Test").as_deref(),
        Some(target)
    );
    assert!(service.codex_session_by_title("Missing Task").is_none());
    assert!(service.codex_session_by_title(" ").is_none());
    // Native receipt discovery opens both viewers before the desktop may
    // publish a generated name. Cached viewers must not mask index changes.
    service.messages(target, 10, None).await.unwrap();
    service.messages(other, 10, None).await.unwrap();

    // A more recently modified rollout with the same name must never steal
    // the AX title binding from the requested session.
    index("Locked Use Test");
    service.rescan().await;
    assert!(service.codex_session_by_title("Locked Use Test").is_none());

    index("Another Task");
    service.rescan().await;
    assert_eq!(
        service.codex_session_by_title("Locked Use Test").as_deref(),
        Some(target)
    );
    assert_eq!(
        service.codex_session_by_title("Another Task").as_deref(),
        Some(other)
    );

    std::fs::write(
        &index_path,
        format!("{{\"id\":\"{target}\",\"thread_name\":\"Renamed Native Task\"}}\n{{\"id\":\"{other}\",\"thread_name\":\"Another Task\"}}\n"),
    ).unwrap();
    service.rescan().await;
    assert_eq!(
        service.session(target).unwrap().title,
        "Renamed Native Task"
    );
    assert_eq!(
        service.native_navigation_title(target),
        Some(("Renamed Native Task".into(), true))
    );
    assert!(service.codex_session_by_title("Locked Use Test").is_none());
    let path = day.join(format!("rollout-2026-09-28T12-00-00-{target}.jsonl"));
    writeln!(std::fs::OpenOptions::new().append(true).open(path).unwrap(),
        "{}", serde_json::json!({"type":"event_msg","payload":{"type":"user_message","message":"Follow-up prompt"}})).unwrap();
    service.messages(target, 10, None).await.unwrap();
    assert_eq!(
        service.session(target).unwrap().title,
        "Renamed Native Task"
    );
    assert_eq!(
        service
            .codex_session_by_title("Renamed Native Task")
            .as_deref(),
        Some(target)
    );
}

/// Claude Desktop lists a renamed session under its new name; the head of
/// the transcript still holds the old one. Sends select the sidebar row by
/// title, so the new title must identify exactly this session.
#[tokio::test]
async fn a_renamed_claude_session_is_found_by_its_new_title() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("projects/-Users-x-tusk");
    std::fs::create_dir_all(&project).unwrap();
    let id = "93ce5c70-7289-48fd-8d80-26ff3e14cfbb";
    let other = "43a1e62f-bf17-466c-a707-6f22e8b24046";
    let path = project.join(format!("{id}.jsonl"));
    let step = |i: usize| {
        format!(
            r#"{{"type":"user","uuid":"u{i}","cwd":"/repo","timestamp":"2026-10-02T13:00:00Z","message":{{"role":"user","content":"step {i} {}"}}}}"#,
            "x".repeat(200)
        ) + "\n"
    };
    let mut text = format!(
        r#"{{"type":"custom-title","customTitle":"iOS 开发基于 macOS","sessionId":"{id}"}}"#
    ) + "\n";
    // More records than the head reader looks at come before the rename.
    for i in 0..200 {
        text += &step(i);
    }
    text += "{\"type\":\"custom-title\",\"customTitle\":\"Tusk iOS 开发\"}\n";
    text += "{\"type\":\"ai-title\",\"aiTitle\":\"Generated later\"}\n";
    std::fs::write(&path, text).unwrap();
    std::fs::write(
        project.join(format!("{other}.jsonl")),
        "{\"type\":\"custom-title\",\"customTitle\":\"磁盘空间分析\"}\n",
    )
    .unwrap();
    let service = AgentService::start(AgentConfig {
        codex_home: None,
        claude_home: Some(dir.path().into()),
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..AgentConfig::default()
    });
    service.rescan().await;
    let found = |title: &str| service.native_session_by_title("claude", title);
    assert_eq!(found("Tusk iOS 开发").as_deref(), Some(id));
    assert_eq!(service.session(id).unwrap().title, "Tusk iOS 开发");
    // A generated title never replaces the user's name, and the old name
    // no longer identifies the session.
    assert!(found("Generated later").is_none());
    assert!(found("iOS 开发基于 macOS").is_none());
    assert_eq!(found("磁盘空间分析").as_deref(), Some(other));

    // An open viewer reads the same title from the whole file.
    service.messages(id, 10, None).await.unwrap();
    assert_eq!(found("Tusk iOS 开发").as_deref(), Some(id));

    // Once the conversation pushes the rename out of the tail window, the
    // known title stays rather than falling back to the head's.
    let mut file = std::fs::File::options().append(true).open(&path).unwrap();
    for i in 200..6000 {
        file.write_all(step(i).as_bytes()).unwrap();
    }
    drop(file);
    assert!(std::fs::metadata(&path).unwrap().len() > 1 << 20);
    service.rescan().await;
    assert_eq!(found("Tusk iOS 开发").as_deref(), Some(id));
    assert!(found("iOS 开发基于 macOS").is_none());
}

#[tokio::test]
async fn lists_pages_and_pushes_appended_messages() {
    let dir = tempfile::tempdir().unwrap();
    let codex_home = dir.path().join("codex");
    let claude_home = dir.path().join("claude");
    let day = codex_home.join("sessions/2026/09/24");
    std::fs::create_dir_all(&day).unwrap();
    let project = claude_home.join("projects/-repo");
    std::fs::create_dir_all(&project).unwrap();

    let codex_id = "0f8d6b3a-2f0e-4c53-9d1a-3a4b5c6d7e8f";
    let codex_path = day.join(format!("rollout-2026-09-24T10-00-00-{codex_id}.jsonl"));
    let mut codex_file = std::fs::File::create(&codex_path).unwrap();
    writeln!(
        codex_file,
        r#"{{"type":"session_meta","payload":{{"id":"{codex_id}","cwd":{}}}}}"#,
        serde_json::json!(dir.path())
    )
    .unwrap();
    writeln!(codex_file, r#"{{"type":"turn_context","payload":{{}}}}"#).unwrap();
    for i in 0..5 {
        writeln!(codex_file, r#"{{"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"m{i}"}}]}}}}"#).unwrap();
    }
    let claude_id = "a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d";
    std::fs::write(
        project.join(format!("{claude_id}.jsonl")),
        format!("{{\"type\":\"user\",\"cwd\":{},\"message\":{{\"role\":\"user\",\"content\":\"hi claude\"}}}}\n", serde_json::json!(dir.path())),
    )
    .unwrap();

    let service = AgentService::start(AgentConfig {
        codex_home: Some(codex_home),
        claude_home: Some(claude_home),
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_millis(50),
        rescan: Duration::from_millis(200),
        ..AgentConfig::default()
    });
    let mut events = service.subscribe();
    service.rescan().await;
    let all = service.list(None, 0);
    assert_eq!(all.len(), 2);
    assert_eq!(
        service.list(Some(muster_agent::claude::PROVIDER), 0).len(),
        1
    );
    let claude = service.session(claude_id).unwrap();
    assert_eq!(claude.title, "hi claude");
    assert_eq!(claude.provider, "claude");

    // Paging backwards by id.
    let (page, more) = service.messages(codex_id, 2, None).await.unwrap();
    assert_eq!(
        page.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
        vec!["m3", "m4"]
    );
    assert!(more);
    let (earlier, more) = service
        .messages(codex_id, 2, Some(&page[0].id))
        .await
        .unwrap();
    assert_eq!(
        earlier.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(),
        vec!["m1", "m2"]
    );
    assert!(more);
    let (first, more) = service
        .messages(codex_id, 2, Some(&earlier[0].id))
        .await
        .unwrap();
    assert_eq!(first.len(), 1);
    assert!(!more);

    // Append: the poll loop pushes the new message.
    writeln!(codex_file, r#"{{"type":"response_item","timestamp":"2026-09-29T04:05:12Z","payload":{{"type":"message","role":"assistant","content":[{{"type":"output_text","text":"reply"}}]}}}}"#).unwrap();
    let pushed = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match events.recv().await {
                Ok(Event::Message { session, message }) if session == codex_id => break message,
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => panic!("closed"),
            }
        }
    })
    .await
    .expect("message pushed");
    assert_eq!(pushed.text, "reply");
    assert_eq!(pushed.role, "assistant");
    assert_eq!(service.session(codex_id).unwrap().message_count, 6);
    // An open viewer must update the time together with its file stat. Otherwise
    // rescan sees the new stat and permanently reuses the stale catalog time.
    let latest = muster_agent::model::parse_ts("2026-09-29T04:05:12Z");
    assert_eq!(service.session(codex_id).unwrap().updated_unix, latest);
    service.rescan().await;
    assert_eq!(service.session(codex_id).unwrap().updated_unix, latest);
    writeln!(codex_file, r#"{{"type":"event_msg","timestamp":"2026-09-29T05:00:00Z","payload":{{"type":"token_count"}}}}"#).unwrap();
    service.rescan().await;
    assert_eq!(service.session(codex_id).unwrap().updated_unix, latest);

    // A new transcript shows up on rescan as a list change.
    let new_id = "1f8d6b3a-2f0e-4c53-9d1a-3a4b5c6d7e8f";
    std::fs::write(
        day.join(format!("rollout-2026-09-24T11-00-00-{new_id}.jsonl")),
        format!(r#"{{"type":"session_meta","payload":{{"id":"{new_id}"}}}}"#),
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match events.recv().await {
                Ok(Event::ListChanged) if service.session(new_id).is_some() => break,
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => panic!("closed"),
            }
        }
    })
    .await
    .expect("list change pushed");
    assert_eq!(
        service.list(Some(muster_agent::codex::PROVIDER), 0).len(),
        2
    );

    // Files and git are confined to the session cwd.
    let listing = service.files(codex_id, "").await.unwrap();
    assert!(listing.entries.iter().any(|e| e.name == "codex" && e.dir));
    assert!(service.file(codex_id, "../x", 0).await.is_err());
}

/// With polling effectively off, the filesystem watcher alone must push an
/// appended message and notice a new transcript. GitHub's macOS runners
/// deliver no FSEvents at all (the poll fallback carries the service
/// there); run it by hand on a real Mac with `--ignored`.
#[tokio::test]
#[cfg_attr(
    target_os = "macos",
    ignore = "FSEvents are not delivered on GitHub's macOS runners"
)]
async fn watcher_pushes_without_polling() {
    let _ = env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("debug"))
        .is_test(true)
        .try_init();
    let dir = tempfile::tempdir().unwrap();
    let codex_home = dir.path().join("codex");
    let day = codex_home.join("sessions/2026/09/25");
    std::fs::create_dir_all(&day).unwrap();
    let id = "2f8d6b3a-2f0e-4c53-9d1a-3a4b5c6d7e8f";
    let path = day.join(format!("rollout-2026-09-25T10-00-00-{id}.jsonl"));
    let mut file = std::fs::File::create(&path).unwrap();
    writeln!(
        file,
        r#"{{"type":"session_meta","payload":{{"id":"{id}","cwd":{}}}}}"#,
        serde_json::json!(dir.path())
    )
    .unwrap();
    writeln!(file, r#"{{"type":"turn_context","payload":{{}}}}"#).unwrap();

    let service = AgentService::start(AgentConfig {
        codex_home: Some(codex_home.clone()),
        claude_home: None,
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..AgentConfig::default()
    });
    let mut events = service.subscribe();
    service.rescan().await;
    // Opening the session makes it a watched transcript.
    let (page, _) = service.messages(id, 10, None).await.unwrap();
    assert!(page.is_empty());

    // The budget is well under the 60 s poll but generous: FSEvents on a
    // macOS CI runner can take seconds to deliver.
    let budget = Duration::from_secs(20);
    let started = Instant::now();
    writeln!(file, r#"{{"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"quick"}}]}}}}"#).unwrap();
    let pushed = tokio::time::timeout(budget, async {
        loop {
            match events.recv().await {
                Ok(Event::Message { session, message }) if session == id => break message,
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => panic!("closed"),
            }
        }
    })
    .await
    .expect("the watcher woke the poll");
    assert_eq!(pushed.text, "quick");
    let latency = started.elapsed();
    assert!(latency < budget, "{latency:?}");
    eprintln!("watcher latency: {latency:?}");

    // A new day directory and transcript: the watcher follows created
    // directories and a create asks for a rescan.
    let later = codex_home.join("sessions/2026/09/26");
    std::fs::create_dir_all(&later).unwrap();
    let new_id = "3f8d6b3a-2f0e-4c53-9d1a-3a4b5c6d7e8f";
    std::fs::write(
        later.join(format!("rollout-2026-09-26T09-00-00-{new_id}.jsonl")),
        format!(r#"{{"type":"session_meta","payload":{{"id":"{new_id}"}}}}"#),
    )
    .unwrap();
    tokio::time::timeout(budget, async {
        loop {
            match events.recv().await {
                Ok(Event::ListChanged) if service.session(new_id).is_some() => break,
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => panic!("closed"),
            }
        }
    })
    .await
    .expect("the new transcript was listed without a timed rescan");
}

/// Discovering an idle transcript must not resume a provider process. Both
/// providers remain readable but require an attached desktop AX controller.
#[tokio::test]
async fn transcript_discovery_never_grants_cli_control() {
    let dir = tempfile::tempdir().unwrap();
    let codex = dir.path().join("codex");
    let claude = dir.path().join("claude");
    let day = codex.join("sessions/2026/09/28");
    let project = claude.join("projects/-fixture");
    std::fs::create_dir_all(&day).unwrap();
    std::fs::create_dir_all(&project).unwrap();
    let codex_id = "01a0e659-2de9-7f63-b80b-3b53fc7754e0";
    let claude_id = "a1b2c3d4-e5f6-4a7b-8c9d-0e1f2a3b4c5d";
    std::fs::write(day.join(format!("rollout-2026-09-28T12-00-00-{codex_id}.jsonl")),
        format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{codex_id}\"}}}}\n{{\"type\":\"turn_context\",\"payload\":{{}}}}\n{{\"type\":\"response_item\",\"payload\":{{\"type\":\"message\",\"role\":\"user\",\"content\":[{{\"type\":\"input_text\",\"text\":\"history\"}}]}}}}\n")).unwrap();
    std::fs::write(
        project.join(format!("{claude_id}.jsonl")),
        "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"history\"}}\n",
    )
    .unwrap();
    let service = AgentService::start(AgentConfig {
        codex_home: Some(codex),
        claude_home: Some(claude),
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        ..AgentConfig::default()
    });
    service.rescan().await;
    for id in [codex_id, claude_id] {
        assert_eq!(service.session(id).unwrap().controller, "none");
        let (messages, _) = service.messages(id, 10, None).await.unwrap();
        assert_eq!(messages[0].text, "history");
        for _ in 0..2 {
            let error = service.send(id, "do not start a CLI").await.unwrap_err();
            assert!(matches!(error, muster_agent::Error::Unavailable(_)));
            assert!(error.to_string().contains("Accessibility"));
        }
        assert!(service.interrupt(id).await.is_err());
        assert_eq!(service.session(id).unwrap().controller, "none");
    }
}

#[tokio::test]
async fn list_recency_uses_messages_not_file_touch_or_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let sessions = home.join("sessions");
    std::fs::create_dir_all(&sessions).unwrap();
    let older = "00000000-0000-0000-0000-000000000001";
    let newer = "00000000-0000-0000-0000-000000000002";
    let record = |time: &str| {
        format!(
            "{{\"type\":\"response_item\",\"timestamp\":\"{time}\",\"payload\":{{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{{\"type\":\"output_text\",\"text\":\"done\"}}]}}}}\n"
        )
    };
    let mut paths = Vec::new();
    for (id, time, mtime) in [
        (older, "2026-09-28T01:00:00Z", 200),
        (newer, "2026-09-28T02:00:00Z", 100),
    ] {
        let path = sessions.join(format!("rollout-{id}.jsonl"));
        std::fs::write(&path, format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\"}}}}\n{}{{\"type\":\"event_msg\",\"timestamp\":\"2026-09-28T09:00:00Z\",\"payload\":{{\"type\":\"token_count\"}}}}\n", record(time))).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_times(
                std::fs::FileTimes::new()
                    .set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(mtime)),
            )
            .unwrap();
        paths.push(path);
    }
    let service = AgentService::start(AgentConfig {
        codex_home: Some(home.into()),
        claude_home: None,
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..Default::default()
    });
    service.rescan().await;
    assert_eq!(service.list(None, 1)[0].id, newer);
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&paths[0])
        .unwrap();
    file.write_all(record("2026-09-28T03:00:00Z").as_bytes())
        .unwrap();
    service.rescan().await;
    assert_eq!(service.list(None, 1)[0].id, older);
    assert_eq!(
        service.list(None, 1)[0].updated_unix,
        muster_agent::model::parse_ts("2026-09-28T03:00:00Z")
    );
}

#[tokio::test]
async fn queue_changes_push_without_a_transcript_write_or_visible_controller() {
    let dir = tempfile::tempdir().unwrap();
    let day = dir.path().join("sessions/2026/10/01");
    std::fs::create_dir_all(&day).unwrap();
    let session = "01a0e659-2de9-7f63-b80b-3b53fc7754e0";
    let record = serde_json::json!({"type":"session_meta","payload":{"id":session}});
    std::fs::write(
        day.join(format!("rollout-2026-10-01T10-00-00-{session}.jsonl")),
        format!("{record}\n"),
    )
    .unwrap();
    let db = rusqlite::Connection::open(dir.path().join("queue_1.sqlite")).unwrap();
    db.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE queued_items (id TEXT, thread_id TEXT, payload_json TEXT, queue_order INTEGER, created_at_ms INTEGER);").unwrap();
    let service = AgentService::start(AgentConfig {
        codex_home: Some(dir.path().into()),
        claude_home: None,
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_millis(30),
        ..AgentConfig::default()
    });
    let mut events = service.subscribe();
    service.rescan().await;
    service.messages(session, 1, None).await.unwrap();
    let payload =
        serde_json::json!({"input":[{"type":"text","text":"queued follow-up","text_elements":[]}]});
    db.execute(
        "INSERT INTO queued_items VALUES ('pending',?1,?2,0,0)",
        rusqlite::params![session, payload.to_string()],
    )
    .unwrap();
    let interaction = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Event::Interaction(q) = events.recv().await.unwrap() {
                if q.kind == "queued_message" {
                    break q;
                }
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(interaction.prompt, "queued follow-up");
    assert_eq!(interaction.options, ["Send now", "Delete"]);
    assert!(service.pending(session).contains(&interaction));
    db.execute("DELETE FROM queued_items", []).unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Event::InteractionResolved {
                interaction: id, ..
            } = events.recv().await.unwrap()
            {
                if id == interaction.id {
                    break;
                }
            }
        }
    })
    .await
    .unwrap();
    assert!(
        service
            .pending(session)
            .iter()
            .all(|i| i.kind != "queued_message")
    );
}

#[tokio::test]
async fn command_line_claude_sessions_are_refused_before_any_desktop_lookup() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("projects/-repo");
    std::fs::create_dir_all(&project).unwrap();
    // The 2026-10-02 18:55 target: a resumable `claude -p` session. Claude.app
    // never showed it, so the sidebar search could only fail after an unlock.
    let cli = "c86f6c98-b9c2-4d8c-9c4f-7291c03453c0";
    let desktop = "93ce5c70-7289-48fd-8d80-26ff3e14cfbb";
    for (id, entrypoint) in [(cli, "sdk-cli"), (desktop, "claude-desktop")] {
        std::fs::write(
            project.join(format!("{id}.jsonl")),
            format!("{{\"type\":\"user\",\"entrypoint\":\"{entrypoint}\",\"cwd\":\"/repo\",\"message\":{{\"role\":\"user\",\"content\":\"hi\"}}}}\n"),
        )
        .unwrap();
    }
    let service = AgentService::start(AgentConfig {
        codex_home: None,
        claude_home: Some(dir.path().into()),
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..AgentConfig::default()
    });
    service.rescan().await;
    let refused = service.require_desktop_input(cli).unwrap_err();
    assert!(
        matches!(&refused, muster_agent::Error::Unavailable(m)
            if m.contains("sdk-cli") && m.contains("cannot be controlled") && m.contains("nothing was sent")),
        "{refused}"
    );
    assert!(service.require_desktop_input(desktop).is_ok());
    assert!(service.require_desktop_input("unknown-session").is_ok());
}

/// The 2026-12-10 report: a Codex CLI in an Orca terminal pane held the
/// thread, the Codex app was not running, and the phone's prompt failed
/// with "not visible in its native app". The catalog keeps the thread on
/// the Codex app's route (ADR 0004), and the refusal for a closed app says
/// where the session was started (ADR 0007).
#[tokio::test]
async fn a_codex_thread_started_in_a_terminal_names_the_terminal_when_the_app_is_closed() {
    let dir = tempfile::tempdir().unwrap();
    let day = dir.path().join("sessions/2026/12/01");
    std::fs::create_dir_all(&day).unwrap();
    let terminal = "0190f0c1-0000-7000-8000-0000000000c1";
    let desktop = "0190f0c1-0000-7000-8000-0000000000d1";
    for (id, originator, source) in [
        (terminal, "codex_cli_rs", "cli"),
        (desktop, "Codex Desktop", "vscode"),
    ] {
        std::fs::write(
            day.join(format!("rollout-2026-12-01T09-00-00-{id}.jsonl")),
            format!(
                "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\",\"cwd\":\"/repo\",\"originator\":\"{originator}\",\"source\":\"{source}\"}}}}\n"
            ),
        )
        .unwrap();
    }
    let service = AgentService::start(AgentConfig {
        codex_home: Some(dir.path().into()),
        claude_home: None,
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..AgentConfig::default()
    });
    service.rescan().await;
    let session = service.session(terminal).expect("the CLI thread is listed");
    assert_eq!(
        (session.provider.as_str(), session.launch.as_str()),
        ("codex", "cli")
    );
    // Still the Codex app's session: nothing refuses it before the app is
    // looked for, so a running Codex app keeps taking its prompts.
    assert!(service.require_desktop_input(terminal).is_ok());
    let refused = muster_agent::route::app_not_running(&session.provider, &session.launch).unwrap();
    assert!(
        refused.contains("started from the command line")
            && refused.contains("Muster reaches only Orca's")
            && refused.contains("Nothing was changed."),
        "{refused}"
    );
    let session = service.session(desktop).expect("the app thread is listed");
    assert_eq!(session.launch, "desktop");
    let refused = muster_agent::route::app_not_running(&session.provider, &session.launch).unwrap();
    assert!(
        refused.starts_with("The Codex app is not running on this Mac"),
        "{refused}"
    );
}

/// The 2026-10-03 Mac-B target: Claude.app had archived the conversation,
/// so its sidebar never listed it and every send failed after an unlock.
#[tokio::test]
async fn sessions_archived_in_claude_app_are_hidden_and_refused_before_unlock() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("projects/-repo");
    std::fs::create_dir_all(&project).unwrap();
    let archived = "b413419f-3897-4cb2-920a-32f938d3d908";
    let shown = "93ce5c70-7289-48fd-8d80-26ff3e14cfbb";
    for id in [archived, shown] {
        std::fs::write(
            project.join(format!("{id}.jsonl")),
            "{\"type\":\"user\",\"entrypoint\":\"claude-desktop\",\"cwd\":\"/repo\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n",
        )
        .unwrap();
    }
    let registry = tempfile::tempdir().unwrap();
    let user = registry.path().join("org/user");
    std::fs::create_dir_all(&user).unwrap();
    for (name, id, is_archived) in [
        ("local_a.json", archived, true),
        ("local_b.json", shown, false),
    ] {
        std::fs::write(
            user.join(name),
            format!(r#"{{"cliSessionId":"{id}","isArchived":{is_archived}}}"#),
        )
        .unwrap();
    }
    let service = AgentService::start(AgentConfig {
        codex_home: None,
        claude_home: Some(dir.path().into()),
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: Some(registry.path().into()),
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..AgentConfig::default()
    });
    service.rescan().await;
    let listed: Vec<String> = service.list(None, 0).into_iter().map(|s| s.id).collect();
    assert_eq!(listed, vec![shown.to_string()]);
    let refused = service.require_desktop_input(archived).unwrap_err();
    assert!(
        matches!(&refused, muster_agent::Error::Unavailable(m)
            if m.contains("archived") && m.contains("Nothing was sent")),
        "{refused}"
    );
    assert!(service.require_desktop_input(shown).is_ok());
    // The send gate names the archive rather than claiming the session ended.
    let refused = service.check_send_target(archived).unwrap_err();
    assert!(
        matches!(&refused, muster_agent::Error::Conflict(m) if m.contains("archived")),
        "{refused}"
    );
    service.check_send_target(shown).unwrap();
}

/// The providers' cloud sessions sit in the same list as the local ones,
/// read through the provider's API once someone opens them, take a prompt
/// where the profile allows it, and offer no files, interrupts or answers.
#[tokio::test]
async fn cloud_sessions_are_listed_read_and_written_through_the_provider_api() {
    use muster_agent::cloud::{Http, Request, Response};
    use std::sync::{Arc, Mutex};

    struct Fake {
        requests: Mutex<Vec<Request>>,
        reply: Mutex<String>,
    }
    #[async_trait::async_trait]
    impl Http for Fake {
        async fn send(&self, request: Request) -> Result<Response, String> {
            self.requests.lock().unwrap().push(request.clone());
            let body = if request.url.contains("/v1/code/sessions?") {
                serde_json::json!({"data": [
                    {"id": "session_cloud1", "title": "Cloud fix", "status": "active", "worker_status": "idle",
                     "created_at": "2026-10-04T10:00:00Z", "last_event_at": "2026-10-04T12:00:00Z",
                     "config": {"sources": [{"type": "git_repository", "url": "https://github.com/o/r", "revision": "main"}]}},
                    {"id": "session_cloud2", "title": "Stopped worker", "status": "active", "worker_status": "stopped",
                     "created_at": "2026-10-03T10:00:00Z", "last_event_at": "2026-10-03T12:00:00Z"}
                ]})
            } else if request
                .url
                .contains("/v1/code/sessions/session_cloud1/events")
                && request.method == "GET"
            {
                serde_json::json!({"data": [
                    {"sequence_num": 1, "payload": {"type": "user", "uuid": "u1", "timestamp": "2026-10-04T12:00:00Z",
                        "message": {"role": "user", "content": "Fix it"}}},
                    {"sequence_num": 2, "payload": {"type": "assistant", "uuid": "a1", "timestamp": "2026-10-04T12:00:05Z",
                        "message": {"role": "assistant", "stop_reason": "end_turn", "content": [{"type": "text", "text": "Done."}]}}}
                ]})
            } else if request.url.contains("/wham/tasks/list") {
                serde_json::json!({"items": [
                    {"id": "task_e_9", "title": "Codex task", "updated_at": 1_759_600_000,
                     "task_status_display": {"environment_label": "o/r",
                         "latest_turn_status_display": {"turn_status": "in_progress"}}}
                ]})
            } else if request.url.contains("/wham/tasks/task_e_9") {
                let reply = self.reply.lock().unwrap().clone();
                serde_json::json!({
                    "current_user_turn": {"input_items": [{"type": "message", "role": "user", "content": [{"content_type": "text", "text": "Write tests"}]}]},
                    "current_assistant_turn": {"turn_status": "in_progress", "output_items": if reply.is_empty() { vec![] } else { vec![serde_json::json!({"type":"message","content":[{"content_type":"text","text":reply}]})] }}
                })
            } else {
                serde_json::json!({"ok": true})
            };
            Ok(Response {
                status: 200,
                body: body.to_string(),
            })
        }
    }

    let dir = tempfile::tempdir().unwrap();
    let claude = dir.path().join("claude");
    let codex = dir.path().join("codex");
    std::fs::create_dir_all(&claude).unwrap();
    std::fs::create_dir_all(&codex).unwrap();
    let expires = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 3600)
        * 1000;
    std::fs::write(
        claude.join(".credentials.json"),
        serde_json::json!({"claudeAiOauth": {"accessToken": "tok", "expiresAt": expires}})
            .to_string(),
    )
    .unwrap();
    std::fs::write(
        codex.join("auth.json"),
        serde_json::json!({"tokens": {"access_token": "opaque-token", "account_id": "acct"}})
            .to_string(),
    )
    .unwrap();
    let fake = Arc::new(Fake {
        requests: Mutex::new(Vec::new()),
        reply: Mutex::new(String::new()),
    });
    let service = AgentService::start(AgentConfig {
        codex_home: Some(codex),
        claude_home: Some(claude),
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        cloud_http: Some(fake.clone()),
        ..AgentConfig::default()
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    let listed = loop {
        let sessions = service.list(None, 0);
        if sessions.len() == 3 {
            break sessions;
        }
        assert!(
            Instant::now() < deadline,
            "cloud sessions never listed: {sessions:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    for row in &listed {
        assert_eq!(
            service.session_provider(&row.id).as_deref(),
            Some(row.provider.as_str())
        );
    }
    let claude_id = "cloud:claude:session_cloud1";
    let codex_id = "cloud:codex:task_e_9";
    let by_id = |id: &str| listed.iter().find(|s| s.id == id).cloned().unwrap();
    let cloud = by_id(claude_id);
    assert_eq!(
        (cloud.mode.as_str(), cloud.controller.as_str()),
        ("cloud", "cloud")
    );
    assert_eq!(
        (cloud.provider.as_str(), cloud.title.as_str()),
        ("claude", "Cloud fix")
    );
    assert_eq!(cloud.cwd, "o/r@main");
    assert_eq!(
        (cloud.state.as_str(), cloud.process_state.as_str()),
        ("idle", "running")
    );
    assert_eq!(by_id(codex_id).state, "running");
    assert_eq!(
        service.list(Some(muster_agent::codex::PROVIDER), 0).len(),
        1
    );
    assert!(service.session(claude_id).is_some());
    assert!(service.pending(claude_id).is_empty());

    let (messages, earlier) = service.messages(claude_id, 0, None).await.unwrap();
    assert!(!earlier);
    let texts: Vec<&str> = messages.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(texts[..2], ["Fix it", "Done."]);
    assert_eq!(
        service.session(claude_id).unwrap().message_count,
        messages.len() as u32
    );
    let (codex_messages, _) = service.messages(codex_id, 0, None).await.unwrap();
    assert_eq!(codex_messages.len(), 1);
    assert_eq!(codex_messages[0].text, "Write tests");
    *fake.reply.lock().unwrap() = "Fresh on re-entry".into();
    let fresh = service.messages(codex_id, 0, None).await.unwrap().0;
    assert!(fresh.iter().any(|m| m.text == "Fresh on re-entry"));
    let _watch = service.watch_session(codex_id);
    let mut live = service.subscribe();
    *fake.reply.lock().unwrap() = "The same reply keeps growing".into();
    tokio::time::timeout(Duration::from_secs(6), async {
        loop {
            if let Event::Reset { session } = live.recv().await.unwrap()
                && session == codex_id
            {
                break;
            }
        }
    })
    .await
    .expect("visible cloud sessions refresh before the 20-second catalog interval");

    assert_eq!(
        service.send_to(claude_id, "And the tests").await.unwrap(),
        claude_id
    );
    let posted = fake
        .requests
        .lock()
        .unwrap()
        .iter()
        .find(|r| r.method == "POST")
        .cloned()
        .expect("the prompt was posted");
    assert!(
        posted
            .url
            .ends_with("/v1/code/sessions/session_cloud1/events")
    );
    assert!(posted.body.unwrap().contains("And the tests"));
    // A stopped worker ended a turn, not the conversation: the list shows
    // the turn's outcome, and a prompt still goes to the provider (ADR 0007).
    let stopped = "cloud:claude:session_cloud2";
    assert_eq!(by_id(stopped).state, "ended");
    assert_eq!(by_id(stopped).last_turn_outcome, "interrupted");
    assert!(cloud.last_turn_outcome.is_empty());
    assert_eq!(
        service.send_to(stopped, "Try again").await.unwrap(),
        stopped
    );
    assert!(
        fake.requests
            .lock()
            .unwrap()
            .iter()
            .any(|r| r.method == "POST"
                && r.url.ends_with("/v1/code/sessions/session_cloud2/events")
                && r.body.as_deref().is_some_and(|b| b.contains("Try again")))
    );
    let refused = service
        .send_to(codex_id, "more")
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("Codex Cloud"), "{refused}");
    let interrupt = service.interrupt(claude_id).await.unwrap_err().to_string();
    assert!(interrupt.contains("Claude Cloud"), "{interrupt}");
    assert!(service.files(claude_id, "").await.is_err());
    assert!(service.require_desktop_input(claude_id).is_err());
    assert!(
        service
            .respond_in_session(claude_id, "x", "Yes", "")
            .await
            .is_err()
    );
    assert!(service.answer_questions(claude_id, "x", &[]).await.is_err());
}

#[tokio::test]
async fn reopening_reads_new_bytes_before_the_background_poll() {
    let dir = tempfile::tempdir().unwrap();
    let day = dir.path().join("sessions/2026/10/05");
    std::fs::create_dir_all(&day).unwrap();
    let id = "01a0e659-2de9-7f63-b80b-3b53fc7754e0";
    let path = day.join(format!("rollout-2026-10-05T12-00-00-{id}.jsonl"));
    let mut file = std::fs::File::create(path).unwrap();
    writeln!(
        file,
        r#"{{"type":"session_meta","payload":{{"id":"{id}"}}}}"#
    )
    .unwrap();
    writeln!(file, r#"{{"type":"turn_context","payload":{{}}}}"#).unwrap();
    let service = AgentService::start(AgentConfig {
        codex_home: Some(dir.path().into()),
        claude_home: None,
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..AgentConfig::default()
    });
    service.rescan().await;
    assert!(service.messages(id, 10, None).await.unwrap().0.is_empty());
    writeln!(file, r#"{{"type":"response_item","payload":{{"type":"message","role":"assistant","content":[{{"type":"output_text","text":"available immediately"}}]}}}}"#).unwrap();
    // No yield for the background timer or filesystem watcher between the
    // write and this read of an already-open viewer.
    let page = service
        .history_page(&muster_proto::v1::AgentMessagesRequest {
            session: id.into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert_eq!(page.messages.last().unwrap().text, "available immediately");
}

#[tokio::test]
async fn active_session_watches_outlive_idle_eviction_and_release_independently() {
    let dir = tempfile::tempdir().unwrap();
    let day = dir.path().join("sessions/2026/10/05");
    std::fs::create_dir_all(&day).unwrap();
    let id = "01a0e659-2de9-7f63-b80b-3b53fc7754e1";
    let path = day.join(format!("rollout-2026-10-05T12-00-00-{id}.jsonl"));
    let mut file = std::fs::File::create(path).unwrap();
    writeln!(
        file,
        r#"{{"type":"session_meta","payload":{{"id":"{id}"}}}}"#
    )
    .unwrap();
    writeln!(file, r#"{{"type":"turn_context","payload":{{}}}}"#).unwrap();
    let service = AgentService::start(AgentConfig {
        codex_home: Some(dir.path().into()),
        claude_home: None,
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_millis(10),
        idle_evict: Duration::from_millis(30),
        rescan: Duration::from_secs(60),
        ..AgentConfig::default()
    });
    service.rescan().await;
    let first = service.watch_session(id);
    let second = service.watch_session(id);
    service.messages(id, 10, None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(first);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut events = service.subscribe();
    writeln!(file, r#"{{"type":"response_item","payload":{{"type":"message","role":"assistant","content":[{{"type":"output_text","text":"still live"}}]}}}}"#).unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Event::Message { session, message } = events.recv().await.unwrap()
                && session == id
                && message.text == "still live"
            {
                break;
            }
        }
    })
    .await
    .expect("a still-watched session must keep publishing after the idle deadline");
    drop(second);
    tokio::time::timeout(Duration::from_secs(2), async {
        while service.session(id).unwrap().message_count != 0 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the final disconnected watch must allow eviction");
}

#[tokio::test]
async fn resumed_transcript_notifies_watchers_to_reload_the_new_segment() {
    let dir = tempfile::tempdir().unwrap();
    let day = dir.path().join("sessions/2026/10/05");
    std::fs::create_dir_all(&day).unwrap();
    let id = "01a0e659-2de9-7f63-b80b-3b53fc7754e2";
    let segment = |name: &str, text: &str, time: &str| {
        std::fs::write(day.join(format!("rollout-{name}-{id}.jsonl")), format!(
            "{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\"}}}}\n{{\"type\":\"turn_context\",\"payload\":{{}}}}\n{{\"type\":\"response_item\",\"timestamp\":\"{time}\",\"payload\":{{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{{\"type\":\"output_text\",\"text\":\"{text}\"}}]}}}}\n"
        )).unwrap();
    };
    segment("first", "old segment", "2026-10-05T10:00:00Z");
    let service = AgentService::start(AgentConfig {
        codex_home: Some(dir.path().into()),
        claude_home: None,
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..AgentConfig::default()
    });
    service.rescan().await;
    let _watch = service.watch_session(id);
    assert_eq!(
        service.messages(id, 10, None).await.unwrap().0[0].text,
        "old segment"
    );
    let mut events = service.subscribe();
    segment("resumed", "new segment", "2026-10-05T11:00:00Z");
    service.rescan().await;
    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Event::Reset { session } = events.recv().await.unwrap()
                && session == id
            {
                break;
            }
        }
    })
    .await
    .expect("a replaced rollout must invalidate the watched history");
    assert_eq!(
        service.messages(id, 10, None).await.unwrap().0[0].text,
        "new segment"
    );
}

#[tokio::test]
async fn claude_queue_is_visible_and_retires_when_provider_dequeues_it() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("projects/test");
    std::fs::create_dir_all(&project).unwrap();
    let session = "11111111-1111-4111-8111-111111111111";
    let path = project.join(format!("{session}.jsonl"));
    std::fs::write(
        &path,
        "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"task\"}}\n",
    )
    .unwrap();
    // A command-line session queues the same way, but no conversation in
    // Claude.app shows its row controls.
    let cli = "22222222-2222-4222-8222-222222222222";
    let cli_path = project.join(format!("{cli}.jsonl"));
    std::fs::write(
        &cli_path,
        "{\"type\":\"user\",\"entrypoint\":\"sdk-cli\",\"message\":{\"role\":\"user\",\"content\":\"task\"}}\n",
    )
    .unwrap();
    let service = AgentService::start(AgentConfig {
        codex_home: None,
        claude_home: Some(dir.path().into()),
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_millis(30),
        ..Default::default()
    });
    service.rescan().await;
    let mut events = service.subscribe();
    service.messages(session, 1, None).await.unwrap();
    service.messages(cli, 1, None).await.unwrap();
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .open(&cli_path)
        .unwrap();
    writeln!(f, "{}", serde_json::json!({"type":"queue-operation", "operation":"enqueue", "sessionId":cli,"content":"follow up"})).unwrap();
    let queued = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Event::Interaction(q) = events.recv().await.unwrap()
                && q.kind == "queued_message"
            {
                break q;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(queued.session, cli);
    assert!(queued.options.is_empty(), "no Claude.app row controls");
    let mut f = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    writeln!(f, "{}", serde_json::json!({"type":"queue-operation", "operation":"enqueue", "sessionId":session,"content":"follow up"})).unwrap();
    let queued = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Event::Interaction(q) = events.recv().await.unwrap()
                && q.kind == "queued_message"
            {
                break q;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(queued.prompt, "follow up");
    assert_eq!(queued.options, ["Send now", "Delete"]);
    assert!(service.pending(session).contains(&queued));
    writeln!(
        f,
        "{}",
        serde_json::json!({"type":"queue-operation", "operation":"dequeue", "sessionId":session})
    )
    .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Event::InteractionResolved { interaction, .. } = events.recv().await.unwrap()
                && interaction == queued.id
            {
                break;
            }
        }
    })
    .await
    .unwrap();
    assert!(service.pending(session).is_empty());
}

#[tokio::test]
async fn index_only_rename_pushes_without_waiting_for_periodic_rescan() {
    let dir = tempfile::tempdir().unwrap();
    let day = dir.path().join("sessions/2026/10/26");
    std::fs::create_dir_all(&day).unwrap();
    let id = "11111111-1111-4111-8111-111111111111";
    std::fs::write(
        day.join(format!("rollout-2026-10-26T12-00-00-{id}.jsonl")),
        format!("{{\"type\":\"session_meta\",\"payload\":{{\"id\":\"{id}\"}}}}\n"),
    )
    .unwrap();
    let index = dir.path().join("session_index.jsonl");
    let write_name = |name: &str| {
        std::fs::write(
            &index,
            format!("{{\"id\":\"{id}\",\"thread_name\":\"{name}\"}}\n"),
        )
        .unwrap()
    };
    write_name("Before");
    let service = AgentService::start(AgentConfig {
        codex_home: Some(dir.path().into()),
        claude_home: None,
        deepseek_home: None,
        orca: Default::default(),
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..AgentConfig::default()
    });
    service.rescan().await;
    let mut events = service.subscribe();
    write_name("After");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if matches!(events.recv().await.unwrap(), Event::ListChanged)
                && service.session(id).is_some_and(|s| s.title == "After")
            {
                break;
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn entry_refresh_uses_native_uuid_title_and_survives_a_sidebar_rescan() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("claude");
    let project = home.join("projects/repo");
    let registry = dir.path().join("desktop");
    let account = registry.join("org/user");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&account).unwrap();
    let id = "11111111-1111-4111-8111-111111111111";
    std::fs::write(project.join(format!("{id}.jsonl")),format!("{{\"type\":\"custom-title\",\"customTitle\":\"Transcript name\",\"sessionId\":\"{id}\"}}\n")).unwrap();
    let path = account.join(format!("local_{id}.json"));
    let rename = |name: &str| {
        std::fs::write(&path,serde_json::json!({"sessionId":format!("local_{id}"),"cliSessionId":id,"title":name,"isArchived":false}).to_string()).unwrap()
    };
    rename("Native name");
    let service = AgentService::start(AgentConfig {
        codex_home: None,
        claude_home: Some(home),
        claude_desktop: Some(registry),
        deepseek_home: None,
        orca: Default::default(),
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..Default::default()
    });
    service.rescan().await;
    let mut events = service.subscribe();
    service.refresh_session_metadata(id).await;
    assert_eq!(service.session(id).unwrap().title, "Native name");
    let event = tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            if let Event::State(s) = events.recv().await.unwrap() {
                break s;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(event.id, id);
    assert_eq!(event.title, "Native name");
    // No active-account sidebar file is present: a scan must not regress to
    // the transcript's older custom-title record.
    service.rescan().await;
    assert_eq!(service.session(id).unwrap().title, "Native name");
    rename("Renamed natively");
    service.refresh_session_metadata(id).await;
    assert_eq!(service.session(id).unwrap().title, "Renamed natively");
}

#[tokio::test]
async fn cli_started_claude_sessions_archive_in_muster_until_new_activity() {
    use muster_proto::v1::{AgentOrganizeRequest, agent_organize_request::Action};
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("claude");
    let project = home.join("projects/repo");
    let registry = dir.path().join("desktop");
    let user = registry.join("org/user");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::create_dir_all(&user).unwrap();
    let desktop = "11111111-1111-4111-8111-111111111111";
    let cli = "22222222-2222-4222-8222-222222222222";
    for (id, entrypoint) in [(desktop, "claude-desktop"), (cli, "cli")] {
        std::fs::write(
            project.join(format!("{id}.jsonl")),
            format!(
                "{{\"type\":\"user\",\"uuid\":\"u-{id}\",\"sessionId\":\"{id}\",\"cwd\":\"/repo\",\"entrypoint\":\"{entrypoint}\",\"message\":{{\"role\":\"user\",\"content\":\"Example task\"}}}}\n"
            ),
        )
        .unwrap();
    }
    std::fs::write(
        user.join(format!("local_{desktop}.json")),
        serde_json::json!({"cliSessionId": desktop, "title": "Example", "isArchived": false})
            .to_string(),
    )
    .unwrap();
    let archive = dir.path().join("muster/session-archive.json");
    let config = AgentConfig {
        codex_home: None,
        claude_home: Some(home),
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: Some(registry),
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        muster_archive: Some(archive.clone()),
        ..AgentConfig::default()
    };
    let service = AgentService::start(config.clone());
    service.rescan().await;
    let listed = |service: &AgentService, id: &str| {
        service
            .list(Some(muster_agent::claude::PROVIDER), 0)
            .into_iter()
            .find(|s| s.id == id)
    };
    let shown = listed(&service, desktop).unwrap();
    assert_eq!(shown.launch, "desktop");
    assert!(!shown.muster_archivable, "Claude.app lists and archives it");
    let shown = listed(&service, cli).unwrap();
    assert_eq!(shown.launch, "cli");
    assert!(shown.muster_archivable);

    let request = |session: &str| AgentOrganizeRequest {
        session: session.into(),
        action: Action::Archive as i32,
        ..Default::default()
    };
    assert!(!service.archives_in_muster(&request(desktop)));
    assert!(service.archives_in_muster(&request(cli)));
    assert_eq!(service.organize(request(cli)).await.unwrap(), cli);
    assert!(listed(&service, cli).is_none());
    assert!(listed(&service, desktop).is_some());
    assert!(archive.exists());

    // A restarted daemon keeps the archive.
    drop(service);
    let service = AgentService::start(config);
    service.rescan().await;
    assert!(listed(&service, cli).is_none());

    // The CLI resumes the session: newer activity lists it again.
    std::fs::File::options()
        .append(true)
        .open(project.join(format!("{cli}.jsonl")))
        .unwrap()
        .set_times(
            std::fs::FileTimes::new()
                .set_modified(std::time::SystemTime::now() + Duration::from_secs(120)),
        )
        .unwrap();
    service.rescan().await;
    assert!(listed(&service, cli).is_some());
}

/// Side chats live under their parent (ADR 0007): neither Muster's journal
/// child nor a Codex thread its parent attached is a catalog row, and both
/// remain the parent's sub-sessions. The attached thread's activity shows
/// on the parent's row, and lookups that are not lists still find it.
#[tokio::test]
async fn side_chats_are_sub_sessions_never_catalog_rows() {
    use muster_agent::controller::{Controller, ProcessIdentity, ProcessState};
    use muster_agent::model::{ControllerKind, SessionState};
    use muster_proto::v1::{AgentSideQuestionRequest, agent_side_question_request::Action};
    const PARENT: &str = "11111111-1111-4111-8111-111111111111";
    const ATTACHED: &str = "22222222-2222-4222-8222-222222222222";
    /// The Codex app shows the attached thread waiting for an approval.
    struct Waiting;
    #[async_trait::async_trait]
    impl Controller for Waiting {
        fn kind(&self) -> ControllerKind {
            ControllerKind::NativeApp
        }
        fn session_id(&self) -> String {
            ATTACHED.into()
        }
        fn state(&self) -> SessionState {
            SessionState::WaitingApproval
        }
        fn process_identity(&self) -> ProcessIdentity {
            ProcessIdentity { pid: 42, start: 10 }
        }
        fn process_state(&self) -> ProcessState {
            ProcessState::Running
        }
        fn pending(&self) -> Vec<muster_agent::PendingInteraction> {
            vec![muster_agent::PendingInteraction {
                id: "attached-approval".into(),
                session: ATTACHED.into(),
                ..Default::default()
            }]
        }
        async fn send(&self, _: &str) -> Result<(), muster_agent::Error> {
            unreachable!()
        }
        async fn respond(&self, _: &str, _: &str, _: &str) -> Result<(), muster_agent::Error> {
            unreachable!()
        }
        async fn interrupt(&self) -> Result<(), muster_agent::Error> {
            unreachable!()
        }
        async fn stop(&self) {}
    }
    let dir = tempfile::tempdir().unwrap();
    let state = rusqlite::Connection::open(dir.path().join("state_5.sqlite")).unwrap();
    state.execute_batch("CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,updated_at INTEGER,source TEXT,thread_source TEXT,originator TEXT,history_mode TEXT,attached_thread_parent_id TEXT,archived INTEGER);").unwrap();
    state.execute("INSERT INTO threads VALUES(?1,'Example task','/workspace/example',10,'vscode','user','Codex Desktop','paginated',NULL,0)", [PARENT]).unwrap();
    state.execute("INSERT INTO threads VALUES(?1,'Attached thread','/workspace/example',11,'vscode','user','Codex Desktop','paginated',?2,0)", [ATTACHED, PARENT]).unwrap();
    rusqlite::Connection::open(dir.path().join("thread_history_1.sqlite"))
        .unwrap()
        .execute_batch("CREATE TABLE thread_items(thread_id TEXT,turn_id TEXT,item_id TEXT,item_json TEXT,created_at_ms INTEGER,rollout_ordinal INTEGER,item_type TEXT);")
        .unwrap();
    let service = AgentService::start(AgentConfig {
        codex_home: Some(dir.path().into()),
        claude_home: None,
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..AgentConfig::default()
    });
    service.rescan().await;
    assert_eq!(service.session(ATTACHED).unwrap().relationship, "sidechat");
    let child = service
        .side_operation(&AgentSideQuestionRequest {
            session: PARENT.into(),
            action: Action::Create as i32,
            ..Default::default()
        })
        .unwrap();
    let ids = |rows: Vec<muster_proto::v1::AgentSession>| -> Vec<String> {
        rows.into_iter().map(|s| s.id).collect()
    };
    assert_eq!(ids(service.catalog_snapshot().sessions), [PARENT]);
    let subsessions = ids(service.session(PARENT).unwrap().subsessions);
    assert!(subsessions.contains(&child), "{subsessions:?}");
    assert!(
        subsessions.iter().any(|id| id == ATTACHED),
        "{subsessions:?}"
    );
    assert!(service.session(&child).is_some());
    // Lookups that are not lists keep both: `list` is complete.
    let mut all = ids(service.list(None, 0));
    all.sort();
    let mut expected = vec![PARENT.to_string(), ATTACHED.into(), child.clone()];
    expected.sort();
    assert_eq!(all, expected);

    // The attached thread waits for an approval in the Codex app.
    service.attach(std::sync::Arc::new(Waiting));
    assert_eq!(service.session(ATTACHED).unwrap().state, "waiting_approval");
    let catalog = service.catalog_snapshot().sessions;
    assert_eq!(ids(catalog.clone()), [PARENT]);
    assert_eq!(catalog[0].descendant_activity, "waiting_approval");
    // The parent's own conversation counts only subagents ("Subagents need
    // attention"); the attached thread shows in its sub-session row.
    let parent = service.session(PARENT).unwrap();
    assert!(parent.descendant_activity.is_empty());
    assert!(
        parent
            .subsessions
            .iter()
            .any(|s| s.id == ATTACHED && s.state == "waiting_approval")
    );
    // `muster respond` names no session: its owner is found by scanning
    // `list` for the interaction, as musterd's native_session does.
    let owner = service
        .list(None, 0)
        .into_iter()
        .find(|s| {
            service
                .pending(&s.id)
                .iter()
                .any(|i| i.id == "attached-approval")
        })
        .map(|s| s.id);
    assert_eq!(owner.as_deref(), Some(ATTACHED));
}

/// ADR 0008, amending archived ADR 0212: Muster's archive of a CLI session also ends
/// its idle child, and leaves the child of a session that is busy alone.
/// Only the fixture's own children are ever signalled.
#[cfg(unix)]
#[tokio::test]
async fn archiving_a_cli_session_ends_its_child_only_when_idle() {
    use muster_agent::cli::{Action, runtime::NativeRuntime};
    use muster_proto::v1::{AgentOrganizeRequest, agent_organize_request::Action as Organize};
    use std::collections::HashMap;
    let dir = tempfile::tempdir().unwrap();
    let fixture =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-cli.py");
    let runtime = NativeRuntime::with_programs(
        &dir.path().join("cli"),
        HashMap::from([("claude".to_owned(), fixture)]),
    )
    .unwrap();
    let config = AgentConfig {
        codex_home: None,
        claude_home: None,
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        muster_archive: Some(dir.path().join("muster/session-archive.json")),
        cli_runtime: Some(runtime),
        ..AgentConfig::default()
    };
    let service = AgentService::start(config);
    let cli = service.cli_source().unwrap().clone();
    let (idle_cwd, busy_cwd) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let idle = cli
        .create(
            idle_cwd.path().to_str().unwrap(),
            "claude",
            "create-idle",
            &HashMap::new(),
        )
        .await
        .unwrap();
    let busy = cli
        .create(
            busy_cwd.path().to_str().unwrap(),
            "claude",
            "create-busy",
            &HashMap::new(),
        )
        .await
        .unwrap();
    // A model read starts a child that runs no turn; a send leaves the
    // other session's turn waiting on a prompt.
    cli.model_options(&idle, None).await.unwrap();
    cli.operation(&busy, "send", Action::Send("hello".into()))
        .await
        .unwrap();
    let pid = |cwd: &std::path::Path| -> i32 {
        std::fs::read_to_string(cwd.join("provider-requests.jsonl"))
            .unwrap()
            .lines()
            .find_map(|line| {
                serde_json::from_str::<serde_json::Value>(line).unwrap()["pid"].as_i64()
            })
            .unwrap() as i32
    };
    let alive = |pid: i32| unsafe { libc::kill(pid, 0) == 0 };
    let (idle_pid, busy_pid) = (pid(idle_cwd.path()), pid(busy_cwd.path()));
    cli.discover().await.unwrap();
    assert!(service.session(&idle).unwrap().process_endable);
    assert!(!service.session(&busy).unwrap().process_endable);

    let request = |session: &str| AgentOrganizeRequest {
        session: session.into(),
        action: Organize::Archive as i32,
        ..Default::default()
    };
    assert!(service.archives_in_muster(&request(&idle)));
    assert_eq!(service.organize(request(&idle)).await.unwrap(), idle);
    let deadline = Instant::now() + Duration::from_secs(3);
    while alive(idle_pid) {
        assert!(
            Instant::now() < deadline,
            "the archived session's child outlived it"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!cli.session(&idle).unwrap().process_endable);
    assert!(service.list(None, 0).iter().all(|s| s.id != idle));

    assert_eq!(service.organize(request(&busy)).await.unwrap(), busy);
    assert!(alive(busy_pid), "a busy session's child was ended");
    assert_eq!(cli.session(&busy).unwrap().process_state, "running");
}

#[tokio::test]
async fn transcript_image_reassembles_original_only_in_its_session_and_slot() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use muster_proto::{attachments::IMAGE_CHUNK, v1::TranscriptImage};
    use sha2::{Digest, Sha256};
    let dir = tempfile::tempdir().unwrap();
    let day = dir.path().join("sessions/2026/09/24");
    std::fs::create_dir_all(&day).unwrap();
    let id = "11111111-1111-4111-8111-111111111111";
    let other = "22222222-2222-4222-8222-222222222222";
    let mut img = image::RgbImage::new(1200, 720);
    let mut seed = 7u32;
    for byte in img.as_mut() {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        *byte = (seed >> 24) as u8;
    }
    let mut output = std::io::Cursor::new(Vec::new());
    img.write_to(&mut output, image::ImageFormat::Png).unwrap();
    let bytes = output.into_inner();
    assert!(bytes.len() > 2 * IMAGE_CHUNK);
    for session in [id, other] {
        let mut file =
            std::fs::File::create(day.join(format!("rollout-2026-09-24T10-00-00-{session}.jsonl")))
                .unwrap();
        writeln!(
            file,
            r#"{{"type":"session_meta","payload":{{"id":"{session}","cwd":"/example"}}}}"#
        )
        .unwrap();
        writeln!(file, r#"{{"type":"turn_context","payload":{{}}}}"#).unwrap();
        let part = if session == id {
            serde_json::json!({"type":"input_image","image_url":format!("data:image/png;base64,{}",STANDARD.encode(&bytes))})
        } else {
            serde_json::json!({"type":"input_text","text":"Sample"})
        };
        writeln!(file, "{}",serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user","content":[part]}})).unwrap();
    }
    let service = codex_service(dir.path());
    service.rescan().await;
    let rows = service.messages(id, 10, None).await.unwrap().0;
    let row = rows.iter().find(|m| !m.preview_jpegs.is_empty()).unwrap();
    assert!(row.preview_jpegs[0].len() <= 16 * 1024);
    let mut query = TranscriptImage {
        message_id: row.id.clone(),
        sha256: row.image_sha256[0].clone(),
        ..Default::default()
    };
    assert_eq!(query.sha256, Sha256::digest(&bytes).to_vec());
    assert!(service.transcript_image(other, &query).await.is_err());
    for bad in [
        TranscriptImage {
            message_id: "missing".into(),
            ..query.clone()
        },
        TranscriptImage {
            index: 1,
            ..query.clone()
        },
        TranscriptImage {
            sha256: vec![0; 32],
            ..query.clone()
        },
        TranscriptImage {
            offset: 17,
            ..query.clone()
        },
        TranscriptImage {
            offset: 3 * IMAGE_CHUNK as u32,
            ..query.clone()
        },
    ] {
        assert!(service.transcript_image(id, &bad).await.is_err());
    }
    let mut assembled = Vec::new();
    loop {
        let part = service.transcript_image(id, &query).await.unwrap();
        assembled.extend(part.content);
        if !part.truncated {
            break;
        }
        query.offset = assembled.len() as u32;
    }
    assert!(assembled == bytes);
}
