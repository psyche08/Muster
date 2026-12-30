use super::*;
use crate::llm::{Action, LlmConfig, LlmRequest, remote_use, replacement, run_with};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const OK: &str = r#"{"choices":[{"message":{"role":"assistant","content":"MUSTER_OK"},"finish_reason":"stop"}],"usage":{"prompt_tokens":9,"completion_tokens":1}}"#;
const REQUEST: &str = "fixture text";
fn body() -> Value {
    json!({"model":"alias","messages":[{"role":"user","content":REQUEST}]})
}
type Hits = Arc<Mutex<Vec<String>>>;
async fn mock(responses: Vec<(u16, &str)>) -> (String, Hits) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let hits = Hits::default();
    let saved = hits.clone();
    let mut responses = responses
        .into_iter()
        .map(|(c, s)| (c, s.to_owned()))
        .collect::<VecDeque<_>>();
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut data = Vec::new();
            loop {
                if socket.read_buf(&mut data).await.unwrap_or(0) == 0 {
                    return;
                }
                let raw = String::from_utf8_lossy(&data);
                if let Some((headers, payload)) = raw.split_once("\r\n\r\n") {
                    let n = headers
                        .lines()
                        .find_map(|line| line.strip_prefix("content-length: "))
                        .unwrap_or("0")
                        .parse::<usize>()
                        .unwrap();
                    if payload.len() >= n {
                        saved.lock().unwrap().push(raw.into_owned());
                        break;
                    }
                }
            }
            let (code, content) = responses.pop_front().unwrap_or((500, String::new()));
            let kind = if content.starts_with('{') {
                "application/json"
            } else {
                "text/event-stream"
            };
            let bytes = format!(
                "HTTP/1.1 {code} Fixture\r\nContent-Type: {kind}\r\nRetry-After: 60\r\nConnection: close\r\n\r\n{content}"
            );
            let _ = socket.write_all(bytes.as_bytes()).await;
            if content.starts_with(": wait") {
                tokio::time::sleep(Duration::from_secs(4)).await;
            }
        }
    });
    (format!("http://{addr}/v1"), hits)
}
fn settings(roots: &[&str]) -> Settings {
    let mut c = LlmConfig {
        translation_gateway: "group".into(),
        translation_model: "alias".into(),
        ..Default::default()
    };
    let mut keys = HashMap::new();
    let mut route = LlmRoute {
        id: "group".into(),
        name: "Group".into(),
        first_content_seconds: 1,
        ..Default::default()
    };
    for (index, root) in roots.iter().enumerate() {
        let id = format!("member-{index}");
        c.gateways.push(LlmGateway {
            id: id.clone(),
            name: id.clone(),
            base_url: root.to_string(),
            ..Default::default()
        });
        keys.insert(id.clone(), format!("test-secret-{index}"));
        route.members.push(LlmMember {
            gateway: id,
            model: format!("real-{index}"),
            protocol: "chat".into(),
            tools: true,
            ..Default::default()
        });
    }
    c.routes.push(route);
    Settings::default().updated(c, &keys).unwrap()
}
pub(super) fn setup(roots: &[&str]) -> (Engine, Session) {
    let engine = Engine::default();
    let session = engine
        .session(Arc::new(settings(roots)), Weak::new(), "group", "alias")
        .unwrap();
    (engine, session)
}
#[test]
fn owner_only_revision_and_private_members() {
    let s = settings(&["http://127.0.0.1:12345"]);
    for action in [
        Action::SaveRoutes,
        Action::SaveCliRoutes,
        Action::ProviderLogin,
        Action::DiscoverModels,
        Action::TestRoute,
    ] {
        assert!(!remote_use(&LlmRequest {
            provider: "codex".into(),
            action: action as i32,
            ..Default::default()
        }));
    }
    let encoded = s.encode().unwrap();
    assert!(serde_json::from_str::<Settings>(&encoded).is_err());
    assert_eq!(Settings::decode(&encoded).unwrap().config, s.config);
    assert!(Settings::decode(&encoded.replace("gateway_v2", "gateway_v3")).is_err());
    let mut c = s.config.clone();
    c.routes.clear();
    c.translation_gateway = "member-0".into();
    let mut edit = LlmRequest {
        action: Action::Save as i32,
        config: Some(Box::new(c)),
        ..Default::default()
    };
    assert!(replacement(&s, edit.clone()).is_err());
    edit.action = Action::SaveRoutes as i32;
    let saved = replacement(&s, edit.clone()).unwrap();
    assert!(replacement(&saved, edit).is_err());
    let legacy = saved.encode().unwrap();
    assert!(!legacy.contains("routes") && !legacy.contains("keyless"));
    assert_eq!(Settings::decode(&legacy).unwrap().config, saved.config);
    let mut c = s.config.clone();
    c.gateways[0].base_url = "https://model.example.invalid".into();
    assert!(super::super::normalize(c.clone()).is_err());
    c.routes[0].allow_external = true;
    assert!(s.updated(c.clone(), &HashMap::new()).is_err());
    c.gateways[0].keyless = true;
    assert!(super::super::normalize(c).is_err());
    assert!(super::super::services(&s.config).inspection.is_none());
}
#[tokio::test]
async fn temporary_failure_retries_only_before_commit() {
    for (code, payload) in [
        (429, ""),
        (503, ""),
        (200, r#"{"error":{"code":"server_error"}}"#),
        (200, "invalid"),
    ] {
        let (a, first) = mock(vec![(code, payload)]).await;
        let (b, second) = mock(vec![(200, OK)]).await;
        let (engine, s) = setup(&[&a, &b]);
        s.probe().await.unwrap();
        let history = engine.recent.lock().unwrap();
        let day = history.usage.values().next().unwrap();
        assert_eq!((day.requests, day.attempts), (1, 2));
        let history = &history.attempts;
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].request_id, history[1].request_id);
        assert_eq!(history[1].result, "ok");
        assert_eq!(history[1].input, Some(9));
        assert_eq!(first.lock().unwrap().len(), 1);
        let hits = second.lock().unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].starts_with("POST /v1/chat/completions "));
        assert!(hits[0].contains("Bearer test-secret-1"));
        assert!(hits[0].contains("real-1"));
        assert!(!hits[0].contains("test-secret-0"));
        assert!(!format!("{history:?}").contains("test-secret"));
        if code == 429 {
            assert!(
                s.generation
                    .breakers
                    .cooling(&target(&s.route.members[0], Protocol::Chat), Instant::now())
            );
        }
    }
}
#[tokio::test]
async fn refusals_and_nonportable_state_never_fall_through() {
    for (code, payload) in [
        (401, ""),
        (403, ""),
        (302, ""),
        (200, r#"{"error":{"type":"content_filter"}}"#),
    ] {
        let (a, first) = mock(vec![(code, payload)]).await;
        let (b, second) = mock(vec![(200, OK)]).await;
        let (_, s) = setup(&[&a, &b]);
        assert!(s.probe().await.is_err());
        assert_eq!(first.lock().unwrap().len(), 1);
        assert!(second.lock().unwrap().is_empty());
    }
    let (a, first) = mock(vec![(200, OK), (503, "")]).await;
    let (b, second) = mock(vec![(200, OK)]).await;
    let (_, s) = setup(&[&a, &b]);
    let follow = json!({"messages":[{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"ok"}]}]});
    assert!(s.send(Protocol::Messages, follow.clone()).await.is_err());
    s.probe().await.unwrap();
    assert!(s.send(Protocol::Messages, follow).await.is_err());
    assert_eq!(first.lock().unwrap().len(), 2);
    assert!(second.lock().unwrap().is_empty());
}
#[tokio::test]
async fn heartbeat_times_out_tool_start_commits_and_eof_interrupts() {
    let (a, first) = mock(vec![(
        200,
        ": wait\n\ndata: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\n",
    )])
    .await;
    let (b,second)=mock(vec![(200,"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"t\",\"function\":{\"name\":\"read\",\"arguments\":\"\"}}]}}]}\n\n")]).await;
    let (c, unused) = mock(vec![(200, OK)]).await;
    let (engine, s) = setup(&[&a, &b, &c]);
    let mut req = body();
    req["stream"] = true.into();
    let Answer::Events(mut rx) = s.send(Protocol::Chat, req).await.unwrap() else {
        panic!()
    };
    assert!(rx.recv().await.unwrap().is_ok());
    assert!(rx.recv().await.unwrap().is_err());
    assert!(rx.recv().await.is_none());
    assert_eq!(first.lock().unwrap().len(), 1);
    assert_eq!(second.lock().unwrap().len(), 1);
    assert!(unused.lock().unwrap().is_empty());
    let log = engine.recent.lock().unwrap();
    let log = &log.attempts;
    assert_eq!(log[0].result, "timeout");
    assert_eq!(log[1].result, "interrupted");
}
#[tokio::test]
async fn saved_revision_revokes_a_waiting_request() {
    let (a, first) = mock(vec![(200, ": wait\n\n")]).await;
    let (b, second) = mock(vec![(200, OK)]).await;
    let (engine, s) = setup(&[&a, &b]);
    let task = tokio::spawn(async move { s.probe().await });
    tokio::time::timeout(Duration::from_secs(2), async {
        while first.lock().unwrap().is_empty() {
            tokio::task::yield_now().await
        }
    })
    .await
    .unwrap();
    engine.invalidate(false);
    assert!(task.await.unwrap().is_err());
    assert!(second.lock().unwrap().is_empty());
    assert_eq!(
        engine.recent.lock().unwrap().attempts[0].result,
        "cancelled"
    );
}
#[tokio::test]
async fn lease_enforces_protocol_alias_host_and_isolation() {
    use crate::ax_gateway::{Destination, Gateway};
    let (a, hits) = mock(vec![(200, OK)]).await;
    let (_, s) = setup(&[&a]);
    let gw = Gateway::default();
    let (root, token, _) = gw
        .open(Destination::Managed(s.clone(), Protocol::Messages))
        .await
        .unwrap();
    let client = reqwest::Client::builder().no_proxy().build().unwrap();
    let post = |path: &str| client.post(format!("{root}/v1/{path}")).bearer_auth(&token);
    let url = format!("{root}/v1/models");
    let models = client
        .get(&url)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .text()
        .await
        .unwrap();
    assert!(models.contains("alias") && !models.contains("real-0"));
    for req in [
        post("responses"),
        post("messages?url=evil"),
        post("messages").header("host", "example.invalid"),
        post("messages").header("Origin", "null"),
        post("messages/count_tokens"),
    ] {
        assert!(
            !req.body(body().to_string())
                .send()
                .await
                .unwrap()
                .status()
                .is_success()
        );
    }
    assert!(
        !post("messages")
            .body(r#"{"model":"real-0"}"#)
            .send()
            .await
            .unwrap()
            .status()
            .is_success()
    );
    assert!(hits.lock().unwrap().is_empty());
    let result = post("messages?beta=true")
        .header("cookie", "private-cookie")
        .body(body().to_string())
        .send()
        .await
        .unwrap();
    assert!(result.status().is_success());
    assert!(result.text().await.unwrap().contains("MUSTER_OK"));
    let raw = hits.lock().unwrap()[0].clone();
    assert!(!raw.contains("private-cookie") && !raw.contains(&token));
    assert!(gw.end(&token));
    assert!(s.expiration().is_cancelled());
    assert_eq!(
        client
            .get(url)
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
}
#[tokio::test]
async fn discovery_is_bounded_and_draft_review_keeps_the_successful_member() {
    let doc = |s: Value| {
        json!({"choices":[{"message":{"content":s.to_string()},"finish_reason":"stop"}]})
            .to_string()
    };
    let (a, first) = mock(vec![
        (
            200,
            r#"{"data":[{"id":"a"},{"id":"a"},{"id":"test-secret-0"}]}"#,
        ),
        (503, ""),
    ])
    .await;
    let (b, second) = mock(vec![
        (
            200,
            &doc(json!({"segments":[{"id":1,"text":"Check output."}]})),
        ),
        (200, &doc(json!({"issue":"","faithful":true}))),
    ])
    .await;
    let (_, s) = setup(&[&a, &b]);
    assert_eq!(
        discover(&s.settings, &Weak::new(), "member-0")
            .await
            .unwrap(),
        ["a"]
    );
    let req = LlmRequest {
        revision: s.settings.config.revision.clone(),
        action: Action::TranslateDraft as i32,
        text: "检查输出。".into(),
        ..Default::default()
    };
    let reply = run_with(&s.settings, req, Some(&s)).await.unwrap();
    assert_eq!(reply.text, "Check output.");
    assert_eq!(first.lock().unwrap().len(), 2);
    assert_eq!(second.lock().unwrap().len(), 2);
}

#[test]
fn ax_lease_only_moves_with_its_binding_or_secret() {
    let mut s = settings(&["http://127.0.0.1:12345"]);
    s.config.ax_gateway = "group".into();
    s.config.ax_model = "alias".into();
    let mut c = s.config.clone();
    c.glossary = "example=fixture".into();
    let glossary = s.updated(c.clone(), &HashMap::new()).unwrap();
    assert!(!s.ax_changed(&glossary).unwrap());
    let keys = HashMap::from([("member-0".into(), "rotated-secret".into())]);
    assert!(s.ax_changed(&s.updated(c.clone(), &keys).unwrap()).unwrap());
    c.routes[0].members[0].model = "changed".into();
    assert!(
        s.ax_changed(&s.updated(c, &HashMap::new()).unwrap())
            .unwrap()
    );
}

#[tokio::test]
async fn a_device_without_its_live_vnet_never_uses_a_lan_or_backup() {
    let (backup, hits) = mock(vec![(200, OK)]).await;
    let mut s = settings(&["http://127.0.0.1:12345", &backup]);
    let g = &mut s.config.gateways[0];
    g.base_url.clear();
    g.device = Some(muster_proto::v1::LlmDeviceTarget {
        device: "12".repeat(32),
        network: "34".repeat(32),
        port: 8000,
        prefix: "/model/v1".into(),
    });
    s.config = super::super::normalize(s.config).unwrap();
    assert_eq!(
        s.config.gateways[0].device.as_ref().unwrap().prefix,
        "/model"
    );
    let engine = Engine::default();
    let s = engine
        .session(Arc::new(s), Weak::new(), "group", "alias")
        .unwrap();
    assert!(s.probe().await.is_err());
    assert!(hits.lock().unwrap().is_empty());
    engine.clear_diagnostics();
    assert!(engine.recent.lock().unwrap().usage.is_empty());
}

#[tokio::test]
async fn invalid_content_after_a_tool_start_in_the_same_packet_cannot_replay() {
    let (a,hits)=mock(vec![(200,"data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"id\":\"call\"}]}}]}\n\ndata: invalid\n\n")]).await;
    let (b, unused) = mock(vec![(200, OK)]).await;
    let (_, s) = setup(&[&a, &b]);
    let mut req = body();
    req["stream"] = true.into();
    assert!(s.send(Protocol::Chat, req).await.is_err());
    assert_eq!(hits.lock().unwrap().len(), 1);
    assert!(unused.lock().unwrap().is_empty());
}

#[tokio::test]
async fn provider_bridge_needs_external_consent_and_keeps_credentials_separate() {
    let (local, first) = mock(vec![(503, "")]).await;
    let (root, second) = mock(vec![(200, OK)]).await;
    let mut s = settings(&[&local, &root]);
    let mut c = s.config.clone();
    c.gateways[0].api_key_header = true;
    for suffix in ["", "/v1"] {
        c.gateways[1].base_url =
            format!("{}/muster-provider{suffix}", root.trim_end_matches("/v1"));
        assert!(s.updated(c.clone(), &s.keys).is_err());
    }
    c.routes[0].allow_external = true;
    let mut direct = c.clone();
    direct.translation_gateway = "member-1".into();
    assert!(s.updated(direct, &s.keys).is_err());
    let mut no_key = c.clone();
    no_key.gateways[1].keyless = true;
    assert!(super::super::normalize(no_key).is_err());
    s = s.updated(c, &s.keys).unwrap();
    let engine = Engine::default();
    let session = engine
        .session(Arc::new(s), Weak::new(), "group", "alias")
        .unwrap();
    session.probe().await.unwrap();
    let local = first.lock().unwrap();
    assert!(local[0].contains("x-api-key: test-secret-0"));
    assert!(!local[0].contains("test-secret-1"));
    let remote = second.lock().unwrap();
    assert!(remote[0].starts_with("POST /muster-provider/v1/chat/completions "));
    assert!(remote[0].contains("Bearer test-secret-1"));
    assert!(!remote[0].contains("test-secret-0"));
}

#[tokio::test]
async fn disabled_provider_keeps_key_but_never_receives_traffic() {
    let (a, first) = mock(vec![(200, OK)]).await;
    let (b, second) = mock(vec![(200, OK)]).await;
    let engine = Engine::default();
    let s = settings(&[&a, &b]);
    let mut c = s.config.clone();
    c.gateways[0].disabled = true;
    let updated = s.updated(c, &HashMap::new()).unwrap();
    assert_eq!(updated.keys, s.keys);
    let session = engine
        .session(Arc::new(updated), Weak::new(), "group", "alias")
        .unwrap();
    session.probe().await.unwrap();
    assert!(first.lock().unwrap().is_empty());
    assert_eq!(second.lock().unwrap().len(), 1);
}
