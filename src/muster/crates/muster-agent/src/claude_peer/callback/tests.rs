use super::*;
use muster_proto::v1::QuestionAnswer;
use std::{fs, os::unix::fs::PermissionsExt};

const SID: &str = "11111111-1111-4111-8111-111111111111";
const OTHER: &str = "22222222-2222-4222-8222-222222222222";

fn event() -> Value {
    json!({"hook_event_name":"PermissionRequest","session_id":SID,"tool_name":"Read",
        "tool_input":{"file_path":"/tmp/example.txt"},"permission_suggestions":[{"type":"addRules"}]})
}

fn quiz() -> Value {
    let mut e = event();
    e["tool_name"] = "AskUserQuestion".into();
    e["tool_input"] = json!({"questions":[
        {"question":"Color?", "header":"Color","multiSelect":false,"options":[{"label":"Blue"},{"label":"Green"}]},
        {"question":"Shapes?", "header":"Shape","multiSelect":true,"options":[{"label":"Circle"},{"label":"Square"}]}]});
    e
}

fn respond(card: &PendingInteraction) -> AgentRespondRequest {
    AgentRespondRequest {
        session: card.session.clone(),
        interaction: card.id.clone(),
        op_id: "op".into(),
        option: ALLOW.into(),
        ..Default::default()
    }
}

#[test]
fn no_permission_persistence_or_reuse() {
    let req = Request::parse(&event()).unwrap();
    let mut r = respond(&req.card);
    let decision = |r: &AgentRespondRequest| {
        serde_json::from_slice::<Value>(&req.decision(r).unwrap()).unwrap()["hookSpecificOutput"]["decision"].clone()
    };
    assert!(req.card.prompt.contains("/tmp/example.txt"));
    assert_eq!(decision(&r), json!({"behavior":"allow"}));
    r.option = DENY.into();
    assert_eq!(decision(&r), json!({"behavior":"deny"}));
    assert!(Request::parse(&event()).unwrap().decision(&r).is_err());
    r.option = "Always allow".into();
    assert!(req.decision(&r).is_err());
    r.option = ALLOW.into();
    r.session = OTHER.into();
    assert!(req.decision(&r).is_err());
    r.session = SID.into();
    r.answers.push(Default::default());
    assert!(req.decision(&r).is_err());
}

#[test]
fn complete_multipage_answers_round_trip_original_input() {
    let e = quiz();
    let req = Request::parse(&e).unwrap();
    let mut r = respond(&req.card);
    assert!(req.decision(&r).is_err());
    r.option.clear();
    let answer = |q: &str, values: &[&str]| QuestionAnswer {
        question_id: q.into(),
        option_ids: values.iter().map(|v| v.to_string()).collect(),
        ..Default::default()
    };
    r.answers = vec![answer("1", &["0", "1"])];
    assert!(req.decision(&r).is_err());
    r.answers.push(answer("0", &["9"]));
    assert!(req.decision(&r).is_err());
    r.answers[1] = answer("0", &["0"]);
    let decision = |r: &AgentRespondRequest| {
        serde_json::from_slice::<Value>(&req.decision(r).unwrap()).unwrap()["hookSpecificOutput"]["decision"].clone()
    };
    let v = decision(&r);
    assert_eq!(v["behavior"], "allow");
    assert_eq!(v["updatedInput"]["questions"], e["tool_input"]["questions"]);
    assert_eq!(
        v["updatedInput"]["answers"],
        json!({"Color?":"Blue","Shapes?":"Circle, Square"})
    );
    r.answers[1] = answer("0", &[]);
    r.answers[1].text = "Amber".into();
    assert_eq!(decision(&r)["updatedInput"]["answers"]["Color?"], "Amber");
    let mut other = req.card.clone();
    other.id = "question:tool-a".into();
    assert!(replaces(&req.card, &other));
    other.session = OTHER.into();
    assert!(!replaces(&req.card, &other));
}

#[test]
fn reject_wrong_events_subagents_and_ambiguous_input() {
    for (k, v) in [
        ("hook_event_name", "PostToolUse"),
        ("agent_id", "child"),
        ("session_id", "remote"),
        ("tool_name", "ExitPlanMode"),
    ] {
        let mut raw = event();
        raw[k] = v.into();
        assert!(Request::parse(&raw).is_none());
    }
    let mut e = quiz();
    e["tool_input"]["questions"][1]["question"] = "Color?".into();
    assert!(Request::parse(&e).is_none());
    let mut e = quiz();
    e["tool_input"]["answers"] = json!({});
    assert!(Request::parse(&e).is_none());
}

fn signed(pid: u32) -> Option<ProcessIdentity> {
    (pid == 43).then_some(ProcessIdentity {
        pid: 42,
        start: crate::model::parse_ts("2026-09-29T01:28:03Z") * 1_000_000 + 20,
    })
}

async fn setup() -> (tempfile::TempDir, Arc<AgentService>, Value) {
    let tmp = tempfile::tempdir().unwrap();
    let registry = tmp.path().join("desktop");
    let user = registry.join("org/user");
    let dir = tmp.path().join("sessions");
    let project = tmp.path().join("projects/example");
    for p in [&user, &dir, &project] {
        fs::create_dir_all(p).unwrap();
    }
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    let desktop = format!("local_{OTHER}");
    fs::write(
        user.join(format!("{desktop}.json")),
        json!({"sessionId":desktop,"cliSessionId":SID,"title":"Test"}).to_string(),
    )
    .unwrap();
    fs::write(dir.join("42.json"),json!({"pid":42,"sessionId":SID,"entrypoint":"claude-desktop","kind":"interactive","pidDomain":"darwin","status":"waiting","procStart":"Tue Sep 29 01:28:03 2026"}).to_string()).unwrap();
    let file = project.join(format!("{SID}.jsonl"));
    let msg = json!({"type":"user","sessionId":SID,"entrypoint":"claude-desktop","cwd":"/tmp","message":{"role":"user","content":"Test"}});
    fs::write(&file, format!("{msg}\n")).unwrap();
    let agent = AgentService::start(crate::AgentConfig {
        claude_home: Some(tmp.path().to_owned()),
        claude_desktop: Some(registry),
        codex_home: None,
        deepseek_home: None,
        orca: Default::default(),
        orca_claude_home: None,
        ..Default::default()
    });
    agent.rescan().await;
    let mut raw = event();
    raw["transcript_path"] = json!(file);
    assert!(agent.bind_callback(SID, 43, signed).is_some());
    (tmp, agent, raw)
}

async fn open(
    agent: &Arc<AgentService>,
    raw: Value,
) -> (UnixStream, AgentRespondRequest, tokio::task::JoinHandle<()>) {
    let (client, server) = UnixStream::pair().unwrap();
    let mut events = agent.subscribe();
    let service = agent.clone();
    let task = tokio::spawn(async move { service.claude_callback(43, server, raw, signed).await });
    let card = timeout(Duration::from_secs(2), async {
        loop {
            if let Event::Interaction(i) = events.recv().await.unwrap() {
                break i;
            }
        }
    })
    .await
    .unwrap();
    assert!(agent.pending(SID).contains(&card));
    assert!(!agent.has_claude_callback(OTHER));
    (client, respond(&card), task)
}

#[tokio::test]
async fn live_callback_requires_authority_and_delivers_once() {
    let (_tmp, agent, raw) = setup().await;
    let (mut client, request, task) = open(&agent, raw).await;
    let result = control_guard::scope(
        Arc::new(|| false),
        agent.respond_claude_callback(&request, signed),
    )
    .await;
    assert!(result.is_err());
    assert!(
        agent
            .respond_claude_callback(&request, |_| None)
            .await
            .is_err()
    );
    assert!(agent.has_claude_callback(SID));
    let first = agent.respond_claude_callback(&request, signed);
    let second = agent.respond_claude_callback(&request, signed);
    let read = async {
        let mut line = String::new();
        tokio::io::AsyncBufReadExt::read_line(
            &mut tokio::io::BufReader::new(&mut client),
            &mut line,
        )
        .await
        .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap()["hookSpecificOutput"]["decision"],
            json!({"behavior":"allow"})
        );
        client.write_u8(1).await.unwrap();
    };
    let (one, two, ()) = tokio::join!(first, second, read);
    assert_ne!(one.is_ok(), two.is_ok());
    task.await.unwrap();
    assert!(!agent.has_claude_callback(SID));
    assert!(
        agent
            .respond_claude_callback(&request, signed)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn disconnect_or_new_worker_cannot_retarget_the_response() {
    let (_tmp, agent, raw) = setup().await;
    let (client, r, task) = open(&agent, raw.clone()).await;
    drop(client);
    task.await.unwrap();
    let (new_client, new, task) = open(&agent, raw).await;
    assert!(agent.respond_claude_callback(&r, signed).await.is_err());
    let changed: Verify = |pid| {
        signed(pid).map(|p| ProcessIdentity {
            pid: p.pid,
            start: p.start + 1,
        })
    };
    assert!(agent.respond_claude_callback(&new, changed).await.is_err());
    drop(new_client);
    task.await.unwrap();
}

#[tokio::test]
async fn wrong_transcript_and_unsigned_helper_never_open_cards() {
    let (_tmp, agent, mut raw) = setup().await;
    for pid in [44, 43] {
        if pid == 43 {
            raw["transcript_path"] = "/tmp/other.jsonl".into();
        }
        let (_client, server) = UnixStream::pair().unwrap();
        timeout(
            Duration::from_secs(1),
            agent.claude_callback(pid, server, raw.clone(), signed),
        )
        .await
        .unwrap();
        assert!(!agent.has_claude_callback(SID));
    }
}

#[tokio::test]
async fn expired_request_leaves_the_provider_in_control() {
    let (_tmp, agent, raw) = setup().await;
    let (mut client, r, task) = open(&agent, raw).await;
    tokio::time::pause();
    tokio::time::advance(WAIT + Duration::from_secs(1)).await;
    task.await.unwrap();
    assert!(agent.respond_claude_callback(&r, signed).await.is_err());
    assert_eq!(client.read(&mut [0; 1]).await.unwrap(), 0);
    assert!(!agent.has_claude_callback(SID));
}

#[tokio::test]
async fn unanswered_delivery_is_unknown_and_cannot_be_replayed() {
    let (_tmp, agent, raw) = setup().await;
    let (client, mut r, task) = open(&agent, raw).await;
    r.option = DENY.into();
    let lost = async move {
        let mut line = String::new();
        tokio::io::AsyncBufReadExt::read_line(&mut tokio::io::BufReader::new(client), &mut line)
            .await
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&line).unwrap()["hookSpecificOutput"]["decision"],
            json!({"behavior":"deny"})
        );
    };
    let (result, ()) = tokio::join!(agent.respond_claude_callback(&r, signed), lost);
    assert!(matches!(result, Err(Error::UnknownOutcome(_))));
    task.await.unwrap();
    assert!(agent.respond_claude_callback(&r, signed).await.is_err());
}

#[tokio::test]
async fn a_multi_page_answer_returns_only_on_its_own_channel() {
    let (_tmp, agent, raw) = setup().await;
    let mut questions = quiz();
    questions["transcript_path"] = raw["transcript_path"].clone();
    let (mut client, mut r, task) = open(&agent, questions).await;
    let (mut other, approval, other_task) = open(&agent, raw).await;
    assert_ne!(r.interaction, approval.interaction);
    r.option.clear();
    r.answers = (0..2)
        .map(|n| QuestionAnswer {
            question_id: n.to_string(),
            option_ids: vec![n.to_string()],
            ..Default::default()
        })
        .collect();
    let reply = async {
        let mut line = String::new();
        tokio::io::AsyncBufReadExt::read_line(
            &mut tokio::io::BufReader::new(&mut client),
            &mut line,
        )
        .await
        .unwrap();
        let v = serde_json::from_str::<Value>(&line).unwrap();
        assert_eq!(
            v["hookSpecificOutput"]["decision"]["updatedInput"]["answers"],
            json!({"Color?":"Blue","Shapes?":"Square"})
        );
        client.write_u8(1).await.unwrap();
    };
    let (result, ()) = tokio::join!(agent.respond_claude_callback(&r, signed), reply);
    result.unwrap();
    task.await.unwrap();
    assert_eq!(agent.callback_cards(SID).len(), 1);
    assert_eq!(
        other.try_read(&mut [0; 1]).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    other.shutdown().await.unwrap();
    other_task.await.unwrap();
}
