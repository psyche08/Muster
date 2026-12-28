use super::*;
fn isolated_config() -> AgentConfig {
    AgentConfig {
        codex_home: None,
        claude_home: None,
        claude_desktop: None,
        deepseek_home: None,
        orca: Default::default(),
        poll: Duration::from_millis(10),
        rescan: Duration::from_millis(20),
        ..Default::default()
    }
}

#[tokio::test]
async fn live_messages_continue_while_catalog_scan_waits() {
    use std::io::Write;
    let temp = tempfile::tempdir().unwrap();
    let id = "11111111-1111-4111-8111-111111111111";
    let project = temp.path().join("projects/synthetic");
    std::fs::create_dir_all(&project).unwrap();
    let path = project.join(format!("{id}.jsonl"));
    std::fs::write(
        &path,
        "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"initial\"}}\n",
    )
    .unwrap();
    let service = AgentService::start(isolated_config());
    // Block startup discovery before the poll task first runs.
    let held = service.scan_lock.lock().await;
    let source = claude::scan(temp.path(), &mut claude::Heads::default())
        .pop()
        .unwrap();
    service
        .inner
        .lock()
        .unwrap()
        .catalog
        .insert(id.into(), source);
    service.ensure_open(id).await.unwrap();
    let mut events = service.subscribe();
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    writeln!(
        file,
        "{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":\"fresh\"}}}}"
    )
    .unwrap();
    let message = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Event::Message { message, .. } = events.recv().await.unwrap() {
                break message;
            }
        }
    })
    .await
    .expect("catalog discovery must not pause message pushes");
    assert_eq!(message.text, "fresh");
    drop(held);
}

#[tokio::test]
async fn healthy_watch_coverage_does_not_periodically_rescan() {
    let service = AgentService::start(isolated_config());
    // Let startup's one scan finish. With no configured roots, coverage is complete.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let temp = tempfile::tempdir().unwrap();
    let project = temp.path().join("projects/synthetic");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join("11111111-1111-4111-8111-111111111111.jsonl"),
        "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"fixture\"}}\n",
    )
    .unwrap();
    let source = claude::scan(temp.path(), &mut claude::Heads::default())
        .pop()
        .unwrap();
    let id = source.id.clone();
    service
        .inner
        .lock()
        .unwrap()
        .catalog
        .insert(id.clone(), source);
    tokio::time::sleep(Duration::from_millis(150)).await;
    assert!(
        service.session(&id).is_some(),
        "a periodic empty full scan erased the fixture"
    );
}

struct Slow {
    meta: model::SessionMeta,
    entered: tokio::sync::mpsc::UnboundedSender<()>,
    release: std::sync::mpsc::Receiver<()>,
}
impl Viewer for Slow {
    fn provider(&self) -> Provider {
        crate::claude::PROVIDER
    }
    fn meta(&self) -> &model::SessionMeta {
        &self.meta
    }
    fn state(&self) -> SessionState {
        SessionState::Idle
    }
    fn path(&self) -> &std::path::Path {
        std::path::Path::new("/tmp/synthetic-transcript")
    }
    fn stamp(&self) -> std::io::Result<(std::time::SystemTime, u64)> {
        Ok((std::time::SystemTime::UNIX_EPOCH, 1))
    }
    fn poll(&mut self) -> std::io::Result<viewer::Polled> {
        self.entered.send(()).unwrap();
        // Returns once the test releases it, or drops the sender on failure.
        let _ = self.release.recv();
        self.meta.title = "late old title".into();
        Ok(viewer::Polled {
            meta_changed: true,
            ..Default::default()
        })
    }
}
#[tokio::test]
async fn indexed_cold_page_precedes_reader_and_source_change_forces_reconciliation() {
    use std::io::Write;
    let temp = tempfile::tempdir().unwrap();
    let id = "22222222-2222-4222-8222-222222222222";
    let project = temp.path().join("projects/synthetic");
    std::fs::create_dir_all(&project).unwrap();
    let path = project.join(format!("{id}.jsonl"));
    let records: String = (0..300).map(|i| format!("{{\"type\":\"user\",\"uuid\":\"m{i}\",\"message\":{{\"role\":\"user\",\"content\":\"message {i}\"}}}}\n")).collect();
    std::fs::write(&path, records).unwrap();
    let service = AgentService::start(AgentConfig {
        history_cache: Some(temp.path().join("index")),
        ..isolated_config()
    });
    let held = service.scan_lock.lock().await;
    let source = claude::scan(temp.path(), &mut claude::Heads::default())
        .pop()
        .unwrap();
    service
        .inner
        .lock()
        .unwrap()
        .catalog
        .insert(id.into(), source);
    service.ensure_open(id).await.unwrap();
    service.inner.lock().unwrap().open.remove(id);
    let mut events = service.subscribe();
    let request = muster_proto::v1::AgentMessagesRequest {
        session: id.into(),
        tail: 10,
        ..Default::default()
    };
    let page = service.history_page(&request).await.unwrap();
    assert_eq!(page.messages.len(), 10);
    assert_eq!(page.messages.last().unwrap().text, "message 299");
    assert!(
        !service.inner.lock().unwrap().open.contains_key(id),
        "indexed page does not wait for full reader initialization"
    );
    // On the current-thread runtime the spawned initializer cannot run
    // until we yield, making the snapshot/watch gap deterministic.
    writeln!(std::fs::OpenOptions::new().append(true).open(&path).unwrap(), "{{\"type\":\"user\",\"uuid\":\"later\",\"message\":{{\"role\":\"user\",\"content\":\"later\"}}}}").unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if matches!(events.recv().await.unwrap(), Event::Reset { session } if session == id) {
                break;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        service
            .history_page(&request)
            .await
            .unwrap()
            .messages
            .last()
            .unwrap()
            .text,
        "later"
    );
    drop(held);
}

#[tokio::test]
async fn slow_poll_releases_catalog_and_cannot_overwrite_replaced_viewer() {
    let service = AgentService::start(AgentConfig {
        codex_home: None,
        claude_home: None,
        claude_desktop: None,
        deepseek_home: None,
        orca: Default::default(),
        poll: Duration::from_secs(60),
        rescan: Duration::from_secs(60),
        ..Default::default()
    });
    // A catalog scan replaces the catalog with what is on disk, which never
    // includes the synthetic source below. The poll loop's startup scan runs
    // as soon as this task first yields, so hold scans off for the whole test
    // instead of letting one race the worker for the source.
    let _scans = service.scan_lock.lock().await;
    let (entered, mut reached) = tokio::sync::mpsc::unbounded_channel();
    let (release, wait) = std::sync::mpsc::channel();
    let meta = model::SessionMeta {
        title: "visible".into(),
        cwd: PathBuf::from("/tmp"),
        updated_unix: 1,
        archived: false,
        state: SessionState::Idle,
    };
    let source = Discovered {
        id: "fixture".into(),
        provider: crate::claude::PROVIDER,
        path: PathBuf::from("/tmp/synthetic-transcript"),
        modified: std::time::SystemTime::UNIX_EPOCH,
        size: 0,
        archived: false,
        hidden: false,
        parent_id: None,
        relation: "",
        meta: meta.clone(),
        custom_title: false,
        entrypoint: None,
        launch: "",
        muster_archivable: false,
    };
    {
        let mut inner = service.inner.lock().unwrap();
        inner.catalog.insert("fixture".into(), source);
        inner.open.insert(
            "fixture".into(),
            Open {
                history_index: Default::default(),
                outline: Default::default(),
                viewer: Some(Box::new(Slow {
                    meta: meta.clone(),
                    entered,
                    release: wait,
                })),
                generation: Arc::new(()),
                meta,
                custom_title: false,
                notice: String::new(),
                progress: None,
                messages: vec![],
                last_used: Instant::now(),
                stat: (std::time::SystemTime::UNIX_EPOCH, 0),
            },
        );
    }
    let polling = service.clone();
    let mut worker = tokio::spawn(async move { polling.poll_open().await });
    // The worker either leases the viewer and blocks in its poll, or finishes
    // without reading it. Either outcome arrives; no deadline is needed.
    tokio::select! {
        entered = reached.recv() => entered.expect("the viewer was dropped without a poll"),
        finished = &mut worker => {
            panic!("polling finished without reading the open transcript: {finished:?}")
        }
    }
    {
        let readable = service.inner.try_lock();
        assert!(
            readable.is_ok(),
            "polling must not hold the catalog mutex during file I/O"
        );
        let mut inner = readable.unwrap();
        let open = inner.open.get_mut("fixture").unwrap();
        assert_eq!(open.meta.title, "visible");
        assert!(open.viewer.is_none());
        open.generation = Arc::new(());
        open.meta.title = "replacement".into();
    }
    // A concurrent poll sees the lease and returns immediately.
    service.poll_transcripts(vec!["fixture".into()]);
    release.send(()).unwrap();
    worker.await.unwrap();
    assert_eq!(
        service.inner.lock().unwrap().open["fixture"].meta.title,
        "replacement"
    );
}

#[tokio::test]
async fn runtime_prefers_last_matching_worker_and_does_not_infer_grandchildren() {
    use controller::ProcessIdentity;
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path().join("sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let id = "11111111-1111-4111-8111-111111111111";
    let path = dir.join(format!("rollout-{id}.jsonl"));
    std::fs::write(
        &path,
        format!(
            "{}\n",
            serde_json::json!({"type":"session_meta","payload":{"id":id}})
        ),
    )
    .unwrap();
    let service = AgentService::start(isolated_config());
    let mut parent = codex::scan(temp.path(), &mut codex::Heads::default())
        .pop()
        .unwrap();
    let mut child = parent.clone();
    child.id = "child".into();
    child.parent_id = Some(id.into());
    child.hidden = true;
    let mut grandchild = child.clone();
    grandchild.id = "grandchild".into();
    grandchild.parent_id = Some(child.id.clone());
    grandchild.path = dir.join("grandchild.jsonl");
    child.path = dir.join("child.jsonl");
    parent.path = temp.path().join("thread_history_1.sqlite");
    let db = parent.path.clone();
    {
        let mut inner = service.inner.lock().unwrap();
        for d in [parent, child, grandchild] {
            inner.catalog.insert(d.id.clone(), d);
        }
    }
    assert!(service.has_session(id));
    assert!(!service.has_session("absent"));
    service.observe_runtime_files(vec![
        (ProcessIdentity { pid: 1, start: 10 }, db),
        (ProcessIdentity { pid: 2, start: 20 }, path.clone()),
        (ProcessIdentity { pid: 3, start: 30 }, path),
    ]);
    {
        let inner = service.inner.lock().unwrap();
        assert_eq!(inner.runtime[id].start, 30);
        assert_eq!(inner.runtime["child"].start, 30);
        assert!(!inner.runtime.contains_key("grandchild"));
    }
    service.observe_runtime_files(vec![]);
    assert!(service.inner.lock().unwrap().runtime.is_empty());
}
