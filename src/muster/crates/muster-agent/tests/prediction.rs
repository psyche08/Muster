//! Composer suggestions (ADR 0010): asked for once per completed turn of a
//! watched Codex or Claude session, carried on its `AgentSession`, and
//! dropped when a new turn starts.

use std::io::Write;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use muster_agent::prediction::{Failure, Predictor, Request};
use muster_agent::{AgentConfig, AgentService, AgentSession, Event};

#[derive(Default)]
struct Fake {
    requests: Mutex<Vec<Request>>,
}

#[async_trait::async_trait]
impl Predictor for Fake {
    async fn predict(&self, request: Request) -> Result<Option<String>, Failure> {
        let text = format!("after {}", request.turn);
        let turn = request.turn.clone();
        self.requests.lock().unwrap().push(request);
        match turn.as_str() {
            "none" => Ok(None),
            "broken" => Err("fork"),
            _ => Ok(Some(text)),
        }
    }
}

fn turn(file: &mut std::fs::File, id: &str, complete: bool) {
    writeln!(
        file,
        r#"{{"type":"event_msg","payload":{{"type":"task_started","turn_id":"{id}"}}}}"#
    )
    .unwrap();
    writeln!(
        file,
        r#"{{"type":"turn_context","payload":{{"turn_id":"{id}"}}}}"#
    )
    .unwrap();
    writeln!(file, r#"{{"type":"response_item","payload":{{"type":"message","role":"user","content":[{{"type":"input_text","text":"ask {id}"}}]}}}}"#).unwrap();
    if complete {
        writeln!(file, r#"{{"type":"response_item","payload":{{"type":"message","role":"assistant","content":[{{"type":"output_text","text":"done {id}"}}]}}}}"#).unwrap();
        writeln!(file, r#"{{"type":"event_msg","timestamp":"2026-10-17T06:00:00Z","payload":{{"type":"task_complete","turn_id":"{id}"}}}}"#).unwrap();
    }
}

async fn suggestion(
    events: &mut tokio::sync::broadcast::Receiver<Event>,
    id: &str,
    wanted: &str,
) -> AgentSession {
    state(events, id, |s| s.composer_suggestion == wanted)
        .await
        .unwrap_or_else(|| panic!("no state with suggestion {wanted:?}"))
}

async fn state(
    events: &mut tokio::sync::broadcast::Receiver<Event>,
    id: &str,
    wanted: impl Fn(&AgentSession) -> bool,
) -> Option<AgentSession> {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match events.recv().await {
                Ok(Event::State(s)) if s.id == id && wanted(&s) => break *s,
                Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => panic!("closed"),
            }
        }
    })
    .await
    .ok()
}

#[tokio::test]
async fn a_watched_codex_session_gets_one_suggestion_per_completed_turn() {
    let dir = tempfile::tempdir().unwrap();
    let day = dir.path().join("sessions/2026/10/17");
    std::fs::create_dir_all(&day).unwrap();
    let id = "01a14a0a-ccc1-7c90-8f40-d84d2ca7e9df";
    let other = "01a14a0a-ccc1-7c90-8f40-d84d2ca7e9e0";
    let path = day.join(format!("rollout-2026-10-17T12-00-00-{id}.jsonl"));
    let mut file = std::fs::File::create(&path).unwrap();
    writeln!(
        file,
        r#"{{"type":"session_meta","payload":{{"id":"{id}","cwd":"/tmp"}}}}"#
    )
    .unwrap();
    turn(&mut file, "t1", true);
    let mut unwatched =
        std::fs::File::create(day.join(format!("rollout-2026-10-17T12-00-01-{other}.jsonl")))
            .unwrap();
    writeln!(
        unwatched,
        r#"{{"type":"session_meta","payload":{{"id":"{other}","cwd":"/tmp"}}}}"#
    )
    .unwrap();
    turn(&mut unwatched, "u1", true);

    let fake = Arc::new(Fake::default());
    let service = AgentService::start(AgentConfig {
        codex_home: Some(dir.path().into()),
        claude_home: None,
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_millis(50),
        rescan: Duration::from_secs(60),
        predictor: Some(fake.clone()),
        ..AgentConfig::default()
    });
    service.rescan().await;
    let mut events = service.subscribe();

    // Watching asks for the turn that ended before.
    let watch = service.watch_session(id);
    service.messages(id, 10, None).await.unwrap();
    suggestion(&mut events, id, "after t1").await;
    let session = service.session(id).unwrap();
    assert_eq!(session.composer_suggestion, "after t1");
    assert_eq!(session.composer_suggestion_state, "ready");
    {
        let requests = fake.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].provider, "codex");
        assert_eq!(requests[0].thread, id);
        assert_eq!(requests[0].turn, "t1");
        assert_eq!(requests[0].rollout.as_deref(), Some(path.as_path()));
    }

    // A new turn makes it stale; its completion brings the next one.
    turn(&mut file, "t2", false);
    suggestion(&mut events, id, "").await;
    writeln!(file, r#"{{"type":"response_item","payload":{{"type":"message","role":"assistant","content":[{{"type":"output_text","text":"done t2"}}]}}}}"#).unwrap();
    writeln!(file, r#"{{"type":"event_msg","timestamp":"2026-10-17T06:01:00Z","payload":{{"type":"task_complete","turn_id":"t2"}}}}"#).unwrap();
    suggestion(&mut events, id, "after t2").await;

    // Another watcher reuses it; an unwatched session is never asked about.
    let again = service.watch_session(id);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let turns: Vec<_> = fake
        .requests
        .lock()
        .unwrap()
        .iter()
        .map(|r| r.turn.clone())
        .collect();
    assert_eq!(turns, ["t1", "t2"]);
    assert_eq!(service.session(other).unwrap().composer_suggestion, "");
    assert_eq!(
        service.session(other).unwrap().composer_suggestion_state,
        ""
    );

    // A turn the provider has nothing for, and one it cannot be asked about,
    // say so instead of looking like a missing feature.
    turn(&mut file, "none", true);
    state(&mut events, id, |s| s.composer_suggestion_state == "empty")
        .await
        .expect("empty state");
    turn(&mut file, "broken", true);
    let broken = state(&mut events, id, |s| {
        s.composer_suggestion_state == "unavailable:fork"
    })
    .await
    .expect("unavailable state");
    assert_eq!(broken.composer_suggestion, "");
    drop((watch, again));
}

fn service(
    codex: Option<&std::path::Path>,
    claude: Option<&std::path::Path>,
    fake: Arc<Fake>,
) -> Arc<AgentService> {
    AgentService::start(AgentConfig {
        codex_home: codex.map(Into::into),
        claude_home: claude.map(Into::into),
        deepseek_home: None,
        orca: Default::default(),
        claude_desktop: None,
        poll: Duration::from_millis(50),
        rescan: Duration::from_secs(60),
        predictor: Some(fake),
        ..AgentConfig::default()
    })
}

/// Every Codex Desktop thread is paginated now: its catalog path is the
/// shared history database, so the turn comes from `thread_turns` and the
/// fork names the thread, never that database (ADR 0010).
#[tokio::test]
async fn a_paginated_codex_thread_is_predicted_by_id() {
    let dir = tempfile::tempdir().unwrap();
    let id = "01a14a0a-ccc1-7c90-8f40-d84d2ca7e9e1";
    let state_db = rusqlite::Connection::open(dir.path().join("state_5.sqlite")).unwrap();
    state_db.execute_batch("CREATE TABLE threads(id TEXT,title TEXT,cwd TEXT,updated_at INTEGER,source TEXT,thread_source TEXT,originator TEXT,history_mode TEXT,attached_thread_parent_id TEXT,archived INTEGER,rollout_path TEXT);").unwrap();
    state_db
        .execute(
            "INSERT INTO threads VALUES(?1,'Example','/workspace/example',10,'vscode','user','Codex Desktop','paginated',NULL,0,'/nonexistent/rollout.jsonl.zst')",
            [id],
        )
        .unwrap();
    let history = rusqlite::Connection::open(dir.path().join("thread_history_1.sqlite")).unwrap();
    history.execute_batch("CREATE TABLE thread_items(thread_id TEXT,turn_id TEXT,item_id TEXT,item_json TEXT,created_at_ms INTEGER,rollout_ordinal INTEGER,item_type TEXT);
        CREATE TABLE thread_turns(thread_id TEXT,turn_id TEXT,rollout_ordinal INTEGER,status TEXT);").unwrap();
    history
        .execute(
            "INSERT INTO thread_items VALUES(?1,'p1','u','{\"type\":\"userMessage\",\"content\":[{\"type\":\"text\",\"text\":\"Run the tests\"}]}',1000,1,'userMessage')",
            [id],
        )
        .unwrap();
    history
        .execute(
            "INSERT INTO thread_turns VALUES(?1,'p1',1,'completed')",
            [id],
        )
        .unwrap();
    let fake = Arc::new(Fake::default());
    let service = service(Some(dir.path()), None, fake.clone());
    service.rescan().await;
    let mut events = service.subscribe();
    let watch = service.watch_session(id);
    suggestion(&mut events, id, "after p1").await;
    {
        let requests = fake.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].rollout, None);
        assert_eq!(requests[0].cwd, std::path::Path::new("/workspace/example"));
    }
    // A running turn takes it away.
    history
        .execute(
            "INSERT INTO thread_turns VALUES(?1,'p2',2,'inProgress')",
            [id],
        )
        .unwrap();
    service.watch_session(id);
    suggestion(&mut events, id, "").await;
    drop(watch);
}

/// Claude Desktop keeps its suggestion in memory only; a watched Claude
/// session gets one per completed turn, keyed by the reply that ended it.
#[tokio::test]
async fn a_watched_claude_session_gets_a_suggestion_after_its_reply() {
    let dir = tempfile::tempdir().unwrap();
    let project = dir.path().join("projects/-repo");
    std::fs::create_dir_all(&project).unwrap();
    let id = "93ce5c70-7289-48fd-8d80-26ff3e14cfb0";
    let path = project.join(format!("{id}.jsonl"));
    let mut file = std::fs::File::create(&path).unwrap();
    let user = |file: &mut std::fs::File, uuid: &str| {
        writeln!(file, r#"{{"type":"user","uuid":"{uuid}","cwd":"/repo","sessionId":"{id}","timestamp":"2026-10-02T13:00:00Z","message":{{"role":"user","content":"ask {uuid}"}}}}"#).unwrap();
    };
    let reply = |file: &mut std::fs::File, uuid: &str| {
        writeln!(file, r#"{{"type":"assistant","uuid":"{uuid}","cwd":"/repo","sessionId":"{id}","timestamp":"2026-10-02T13:00:01Z","message":{{"id":"m-{uuid}","role":"assistant","stop_reason":"end_turn","content":[{{"type":"text","text":"done"}}]}}}}"#).unwrap();
    };
    user(&mut file, "u1");
    reply(&mut file, "a1");
    let fake = Arc::new(Fake::default());
    let service = service(None, Some(dir.path()), fake.clone());
    service.rescan().await;
    let mut events = service.subscribe();
    let watch = service.watch_session(id);
    service.messages(id, 10, None).await.unwrap();
    suggestion(&mut events, id, "after a1").await;
    {
        let requests = fake.requests.lock().unwrap();
        assert_eq!(requests[0].provider, "claude");
        assert_eq!(requests[0].rollout, None);
        assert_eq!(requests[0].cwd, std::path::Path::new("/repo"));
        // The fork's size check reads the transcript's size.
        assert_eq!(
            requests[0].transcript_bytes,
            std::fs::metadata(&path).unwrap().len()
        );
    }
    // The next prompt starts a turn: the suggestion goes, and the reply
    // that ends it brings the next one.
    user(&mut file, "u2");
    suggestion(&mut events, id, "").await;
    reply(&mut file, "a2");
    suggestion(&mut events, id, "after a2").await;
    drop(watch);
}
