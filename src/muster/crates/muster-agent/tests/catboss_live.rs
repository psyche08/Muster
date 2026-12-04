#![cfg(unix)]
//! Live CatBoss checks (ADRs 0336 and 0374) against the host's own gateway
//! and native CLIs, through Muster's real program discovery. Ignored by
//! default, and skipped unless `MUSTER_LIVE_CATBOSS=1`:
//!
//! ```text
//! MUSTER_LIVE_CATBOSS=1 cargo test -p muster-agent --test catboss_live -- --ignored --nocapture
//! ```
//!
//! Each session test sends one short prompt. Every CLI profile, journal and
//! working directory is a temporary directory; no gateway key is printed.
use muster_agent::cli::{
    Action, Source,
    runtime::{CreateOptions, NativeRuntime, catboss},
};
use muster_agent::native_runtime::{self, Destination, Inventory, Route, RouteKind};
use muster_proto::v1::AgentMessagesRequest;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::time::{Duration, Instant};

const PROMPT: &str = "Reply with exactly the word OK and nothing else.";
const CLAUDE_MODEL: &str = "claude/claude-haiku-5-5";
const CODEX_MODEL: &str = "codex/gpt-5.6-luna";
const TURN_LIMIT: Duration = Duration::from_secs(120);

fn live() -> bool {
    let on = std::env::var("MUSTER_LIVE_CATBOSS").as_deref() == Ok("1");
    if !on {
        eprintln!("MUSTER_LIVE_CATBOSS is not 1; skipping the live CatBoss check");
    }
    on
}

/// The model IDs the gateway on `port` lists, read with the same bearer the
/// CLI children are given. Only IDs are kept.
fn gateway_models(port: u16) -> Vec<String> {
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port))
        .unwrap_or_else(|e| panic!("CatBoss gateway on 127.0.0.1:{port} is not reachable: {e}"));
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    write!(
        stream,
        "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer catboss-muster\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = Vec::new();
    stream.read_to_end(&mut response).unwrap();
    let response = String::from_utf8_lossy(&response);
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or_default();
    assert!(
        head.starts_with("HTTP/1.1 200"),
        "gateway answered {:?}",
        head.lines().next()
    );
    let body = if head
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        unchunk(body)
    } else {
        body.to_owned()
    };
    let catalog: serde_json::Value = serde_json::from_str(&body).expect("gateway model catalog");
    catalog["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["id"].as_str().map(str::to_owned))
        .collect()
}

fn unchunk(mut body: &str) -> String {
    let mut out = String::new();
    while let Some((size, rest)) = body.split_once("\r\n") {
        let size = usize::from_str_radix(size.trim(), 16).unwrap_or(0);
        if size == 0 || rest.len() < size {
            break;
        }
        out.push_str(&rest[..size]);
        body = rest[size..].trim_start_matches("\r\n");
    }
    out
}

/// One CatBoss CLI session of `agent` on `model`: create it, send
/// [`PROMPT`] once, wait for the turn to settle, and return the assistant's
/// text. Fails with the session's history when the turn does not complete.
async fn one_turn(agent: &str, model: &str) -> String {
    let port = catboss::port().expect("gateway port");
    let listed = gateway_models(port);
    assert!(
        listed.iter().any(|m| m == model),
        "the gateway does not list {model}"
    );
    let journal = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let directory = cwd.path().canonicalize().unwrap();
    let directory = directory.to_str().unwrap();
    // Real discovery, as the daemon opens it: no injected programs.
    let runtime = NativeRuntime::open(journal.path()).unwrap();
    let (events, _) = tokio::sync::broadcast::channel(1024);
    let source = Source::new(runtime, events);
    let options = CreateOptions {
        catboss_model: model.into(),
        ..Default::default()
    };
    let id = source
        .create_with(directory, agent, "live-create", &HashMap::new(), &options)
        .await
        .unwrap();
    source
        .operation(&id, "live-send", Action::Send(PROMPT.into()))
        .await
        .unwrap();
    let started = Instant::now();
    let outcome = loop {
        source.refresh(&id).await.unwrap();
        let row = source.session(&id).unwrap();
        let pending = source.pending(&id);
        assert!(
            pending.is_empty(),
            "{agent} asked for an interaction: {:?}",
            pending.iter().map(|p| &p.prompt).collect::<Vec<_>>()
        );
        if !row.last_turn_outcome.is_empty() && row.state != "running" {
            break row.last_turn_outcome;
        }
        if started.elapsed() > TURN_LIMIT {
            break format!("timed out in state {:?}", row.state);
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    };
    let history = source
        .history(&AgentMessagesRequest {
            session: id.clone(),
            ..Default::default()
        })
        .await
        .unwrap();
    let transcript: Vec<_> = history
        .messages
        .iter()
        .map(|m| format!("{}/{}: {}", m.role, m.kind, m.text))
        .collect();
    source.shutdown();
    drop(source);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        outcome, "completed",
        "{agent} {model} turn did not complete: {transcript:#?}"
    );
    let reply = history
        .messages
        .iter()
        .filter(|m| m.role == "assistant")
        .map(|m| m.text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let reported: Vec<_> = history
        .messages
        .iter()
        .filter_map(|m| m.usage.as_ref())
        .map(|u| u.model.as_str())
        .collect();
    eprintln!(
        "{agent} {model}: completed in {:.1} s, reply {reply:?}, usage models {reported:?}",
        started.elapsed().as_secs_f64()
    );
    // The CLI itself reports running the CatBoss model for the turn.
    assert!(
        reported.contains(&model),
        "{agent} reported {reported:?}, not {model}"
    );
    // The private profile lives in the temporary journal, never in the
    // personal configuration.
    let profiles = journal.path().canonicalize().unwrap().join("catboss");
    assert!(
        std::fs::read_dir(&profiles).unwrap().count() == 1,
        "one private CLI profile under the journal"
    );
    reply
}

#[tokio::test]
#[ignore = "requires the CatBoss gateway and native CLIs on this Mac"]
async fn a_claude_catboss_session_answers_through_the_gateway() {
    if !live() {
        return;
    }
    let reply = one_turn("claude", CLAUDE_MODEL).await;
    assert!(reply.contains("OK"), "{reply:?}");
}

#[tokio::test]
#[ignore = "requires the CatBoss gateway and native CLIs on this Mac"]
async fn a_codex_catboss_session_answers_through_the_gateway() {
    if !live() {
        return;
    }
    let reply = one_turn("codex", CODEX_MODEL).await;
    assert!(reply.contains("OK"), "{reply:?}");
}

/// ADR 0374: a CatBoss route on this Mac resolves to the native CLI that
/// real discovery finds, with the gateway port the sessions use, and that
/// port serves the route's model.
#[test]
#[ignore = "requires the CatBoss gateway and native CLIs on this Mac"]
fn a_catboss_route_resolves_to_the_native_cli_and_the_gateway_port() {
    if !live() {
        return;
    }
    for (provider, model) in [("claude", CLAUDE_MODEL), ("codex", CODEX_MODEL)] {
        // The daemon probes with its desktop inventory; a CatBoss route
        // does not read it.
        let inventory = Inventory::probe(provider, None, None);
        let (program, port) = inventory
            .catboss()
            .unwrap_or_else(|e| panic!("{provider}: CatBoss unavailable: {e:?}"));
        assert_eq!(port, catboss::port().unwrap());
        assert!(native_runtime::native_executable(program), "{provider}");
        let route = Route {
            kind: RouteKind::Catboss,
            catboss_model: model.into(),
            ..Default::default()
        };
        let stored = native_runtime::validate_route(provider, route.clone(), &inventory).unwrap();
        assert_eq!(stored, route);
        let destination = native_runtime::route_destination(&stored, &inventory).unwrap();
        assert_eq!(
            destination,
            Destination::Gateway {
                program: program.to_path_buf(),
                model: model.into(),
            },
            "{provider}"
        );
        assert!(
            gateway_models(port).iter().any(|m| m == model),
            "{provider}: the gateway on the resolved port does not list {model}"
        );
        eprintln!(
            "{provider}: CatBoss route -> {} via 127.0.0.1:{port}, model {model}",
            program.display()
        );
    }
}
