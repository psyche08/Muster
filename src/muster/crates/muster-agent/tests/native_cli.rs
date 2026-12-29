#![cfg(unix)]
use muster_agent::cli::{
    Action, Source,
    runtime::{CreateOptions, NativeRuntime},
};
use muster_proto::v1::AgentMessagesRequest;
use std::{collections::HashMap, path::PathBuf, time::Duration};
fn programs() -> HashMap<String, PathBuf> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/native-cli.py");
    [("codex".into(), path.clone()), ("claude".into(), path)]
        .into_iter()
        .collect()
}
/// How long a wait for something the fixture will do may take before the
/// test fails. It bounds a hang; no step relies on it as a pause.
const SETTLE: Duration = Duration::from_secs(10);
async fn wait_prompt(source: &Source, id: &str) -> muster_proto::v1::PendingInteraction {
    let deadline = std::time::Instant::now() + SETTLE;
    loop {
        source.refresh(id).await.unwrap();
        if let Some(p) = source.pending(id).first() {
            return p.clone();
        }
        assert!(
            std::time::Instant::now() < deadline,
            "prompt did not arrive"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
/// Refreshes until the journal shows a turn boundary with `text`. A provider
/// acknowledges an interrupt before it reports the turn's end, and the end
/// is journaled after that (ADR 0001).
async fn wait_turn(source: &Source, id: &str, text: &str) {
    let request = AgentMessagesRequest {
        session: id.into(),
        ..Default::default()
    };
    let deadline = std::time::Instant::now() + SETTLE;
    loop {
        // One journal read: the row's updated time matches these messages.
        let history = source.history(&request).await.unwrap();
        if history.messages.iter().any(|m| m.text == text) {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no turn boundary {text:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
#[tokio::test]
async fn rust_runtime_owns_both_cli_protocols_and_persists_sessions() {
    for agent in ["codex", "claude"] {
        let dir = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let runtime = NativeRuntime::with_programs(dir.path(), programs()).unwrap();
        let (events, _) = tokio::sync::broadcast::channel(64);
        let source = Source::new(runtime.clone(), events);
        let id = source
            .create(
                cwd.path().to_str().unwrap(),
                agent,
                "create-one",
                &HashMap::new(),
            )
            .await
            .unwrap();
        let provider = format!("{agent}-cli");
        assert!(id.starts_with(&format!("{provider}:")));
        let row = source.session(&id).unwrap();
        assert_eq!(
            (row.provider.as_str(), row.mode.as_str()),
            (provider.as_str(), "cli")
        );
        assert!(row.updated_unix > 0);
        assert_eq!(
            source
                .create(
                    cwd.path().to_str().unwrap(),
                    agent,
                    "create-one",
                    &HashMap::new()
                )
                .await
                .unwrap(),
            id
        );
        source
            .operation(&id, "send-one", Action::Send("hello".into()))
            .await
            .unwrap();
        let prompt = wait_prompt(&source, &id).await;
        assert_eq!(prompt.options, vec!["Allow once", "Deny"]);
        assert!(
            source
                .operation(
                    &id,
                    "bad",
                    Action::Respond {
                        interaction: prompt.id.clone(),
                        option: "Allow forever".into()
                    }
                )
                .await
                .is_err()
        );
        source
            .operation(
                &id,
                "approve",
                Action::Respond {
                    interaction: prompt.id.clone(),
                    option: "Allow once".into(),
                },
            )
            .await
            .unwrap();
        assert!(
            source
                .operation(
                    &id,
                    "stale",
                    Action::Respond {
                        interaction: prompt.id,
                        option: "Allow once".into()
                    }
                )
                .await
                .is_err()
        );
        wait_turn(&source, &id, "Turn: completed").await;
        let request = AgentMessagesRequest {
            session: id.clone(),
            ..Default::default()
        };
        let history = source.history(&request).await.unwrap();
        assert_eq!(
            history
                .messages
                .iter()
                .filter(|m| m.text == "Verified **Rust** response")
                .count(),
            1
        );
        assert!(!history.messages.iter().any(|m| m.text == "Partial"));
        source
            .operation(&id, "send-two", Action::Send("second turn".into()))
            .await
            .unwrap();
        wait_prompt(&source, &id).await;
        source
            .operation(&id, "interrupt", Action::Interrupt)
            .await
            .unwrap();
        // The interrupt returns on the provider's acknowledgement; the turn's
        // end, and the prompt it cancels, are journaled after it.
        let interrupted = if agent == "codex" {
            "Turn: interrupted"
        } else {
            "Turn: failed"
        };
        wait_turn(&source, &id, interrupted).await;
        let updated_unix = source.session(&id).unwrap().updated_unix;
        source.shutdown();
        drop(source);
        drop(runtime);
        tokio::time::sleep(Duration::from_millis(150)).await;
        let runtime = NativeRuntime::with_programs(dir.path(), programs()).unwrap();
        let (events, _) = tokio::sync::broadcast::channel(64);
        let source = Source::new(runtime, events);
        source.discover().await.unwrap();
        assert_eq!(source.list()[0].id, id);
        assert_eq!(source.list()[0].updated_unix, updated_unix);
        assert!(
            source
                .history(&request)
                .await
                .unwrap()
                .messages
                .iter()
                .any(|m| m.text == "Verified **Rust** response")
        );
        assert!(
            source.pending(&id).is_empty(),
            "old process callbacks must not survive restart"
        );
        source
            .operation(&id, "send-three", Action::Send("resume".into()))
            .await
            .unwrap();
        wait_prompt(&source, &id).await;
        let requests = std::fs::read_to_string(cwd.path().join("provider-requests.jsonl")).unwrap();
        if agent == "codex" {
            assert!(requests.contains("thread/resume"));
        } else {
            // ADR 0008: the first child started the conversation under the
            // name Muster journaled, and the child after the restart resumed
            // that same name.
            let argv: Vec<Vec<String>> = requests
                .lines()
                .filter_map(|line| {
                    let frame: serde_json::Value = serde_json::from_str(line).ok()?;
                    serde_json::from_value(frame.get("argv")?.clone()).ok()
                })
                .collect();
            let named = |child: &[String], flag: &str| {
                child
                    .windows(2)
                    .find(|pair| pair[0] == flag)
                    .map(|pair| pair[1].clone())
            };
            let first =
                named(&argv[0], "--session-id").expect("first child names its conversation");
            assert_eq!(named(argv.last().unwrap(), "--resume"), Some(first));
        }
        source.shutdown();
    }
}
#[tokio::test]
async fn lost_provider_receipt_is_unknown_and_is_not_replayed() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let runtime = NativeRuntime::with_programs(dir.path(), programs()).unwrap();
    let (events, _) = tokio::sync::broadcast::channel(64);
    let source = Source::new(runtime, events);
    let id = source
        .create(
            cwd.path().to_str().unwrap(),
            "codex",
            "create",
            &HashMap::new(),
        )
        .await
        .unwrap();
    assert!(matches!(
        source
            .operation(&id, "send", Action::Send("lost receipt".into()))
            .await,
        Err(muster_agent::Error::UnknownOutcome(_))
    ));
    tokio::time::sleep(Duration::from_millis(100)).await;
    source.refresh(&id).await.unwrap();
    let requests = std::fs::read_to_string(cwd.path().join("provider-requests.jsonl")).unwrap();
    assert_eq!(
        requests
            .lines()
            .filter(|l| l.contains("turn/start"))
            .count(),
        1
    );
    source.shutdown();
}

#[tokio::test]
async fn question_cards_validate_options_and_route_exact_answers() {
    for agent in ["codex", "claude"] {
        let dir = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let rt = NativeRuntime::with_programs(dir.path(), programs()).unwrap();
        let (events, _) = tokio::sync::broadcast::channel(64);
        let source = Source::new(rt, events);
        let id = source
            .create(
                cwd.path().to_str().unwrap(),
                agent,
                "create",
                &HashMap::new(),
            )
            .await
            .unwrap();
        source
            .operation(&id, "send", Action::Send("question".into()))
            .await
            .unwrap();
        let p = wait_prompt(&source, &id).await;
        assert_eq!(p.kind, "question");
        assert_eq!(p.questions[0].options[0].label, "Safe");
        let answer = |option: &str| Action::Answers {
            interaction: p.id.clone(),
            answers: vec![muster_proto::v1::QuestionAnswer {
                question_id: p.questions[0].id.clone(),
                option_ids: vec![option.into()],
                text: String::new(),
            }],
        };
        assert!(
            source
                .operation(&id, "invalid", answer("not offered"))
                .await
                .is_err()
        );
        source.operation(&id, "valid", answer("0")).await.unwrap();
        assert!(
            source
                .operation(&id, "duplicate", answer("0"))
                .await
                .is_err()
        );
        source.shutdown();
    }
}

/// A session's environment has to reach the process that does the work: an
/// external scheduler's per-task credential is what lets the agent act on its
/// own issue, and the daemon cannot hold it (archived ADR 0009 §7).
#[tokio::test]
async fn a_sessions_environment_reaches_its_provider_child() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let runtime = NativeRuntime::with_programs(dir.path(), programs()).unwrap();
    let (events, _) = tokio::sync::broadcast::channel(64);
    let source = Source::new(runtime.clone(), events);
    let env: HashMap<String, String> = [
        ("MUSTER_TEST_TOKEN".to_owned(), "task-scoped".to_owned()),
        ("MUSTER_TEST_TASK".to_owned(), "WS-1".to_owned()),
    ]
    .into_iter()
    .collect();
    let id = source
        .create(cwd.path().to_str().unwrap(), "codex", "create-env", &env)
        .await
        .unwrap();
    // The child starts lazily, on the first write.
    source
        .operation(&id, "send-env", Action::Send("hello".into()))
        .await
        .unwrap();

    let log = cwd.path().join("provider-requests.jsonl");
    let mut reported = None;
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(&log) {
            reported = text
                .lines()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .find_map(|frame| frame.get("env").cloned());
            if reported.is_some() {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let reported = reported.expect("the fixture reported its session environment");
    assert_eq!(reported["MUSTER_TEST_TOKEN"], "task-scoped");
    assert_eq!(reported["MUSTER_TEST_TASK"], "WS-1");
    source.shutdown();
}

/// The PATH the fixture reports for the session created with `env`.
async fn child_path(env: HashMap<String, String>) -> String {
    let dir = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let runtime = NativeRuntime::with_programs(dir.path(), programs()).unwrap();
    let (events, _) = tokio::sync::broadcast::channel(64);
    let source = Source::new(runtime.clone(), events);
    let id = source
        .create(cwd.path().to_str().unwrap(), "claude", "create-path", &env)
        .await
        .unwrap();
    source
        .operation(&id, "send-path", Action::Send("hello".into()))
        .await
        .unwrap();
    let log = cwd.path().join("provider-requests.jsonl");
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(&log) {
            let reported = text
                .lines()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .find_map(|frame| {
                    frame
                        .get("path")
                        .and_then(|p| p.as_str())
                        .map(str::to_owned)
                });
            if let Some(path) = reported {
                source.shutdown();
                return path;
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the fixture did not report its PATH")
}

/// A daemon started by launchd has only the system directories on its PATH.
/// The child gets the user's directories in front of it (ADR 0008), so the
/// tools a session runs are found as in a login shell; the daemon's own
/// entries follow in their order.
#[tokio::test]
async fn a_provider_child_gets_the_users_directories_on_its_path() {
    let path = child_path(HashMap::new()).await;
    let daemon = std::env::var("PATH").unwrap_or_default();
    assert!(
        path.ends_with(&daemon),
        "{path:?} should end with {daemon:?}"
    );
    let entries: Vec<PathBuf> = std::env::split_paths(&path).collect();
    let home = std::env::home_dir().unwrap();
    for dir in [
        home.join(".local/bin"),
        PathBuf::from("/opt/homebrew/bin"),
        PathBuf::from("/usr/local/bin"),
    ] {
        if dir.is_dir() {
            assert!(entries.contains(&dir), "{dir:?} missing from {path:?}");
        }
    }
}

/// A session that names its own PATH gets exactly that one.
#[tokio::test]
async fn a_sessions_own_path_wins() {
    let own = format!(
        "/nonexistent/muster-test:{}",
        std::env::var("PATH").unwrap()
    );
    let env = [("PATH".to_owned(), own.clone())].into_iter().collect();
    assert_eq!(child_path(env).await, own);
}

/// The environment is session state the journal must not hold: it carries a
/// caller's credential, and a session resumed after a restart has to be given
/// a fresh one rather than reuse an expired one from disk.
#[tokio::test]
async fn a_sessions_environment_is_not_written_to_the_journal() {
    let dir = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let runtime = NativeRuntime::with_programs(dir.path(), programs()).unwrap();
    let (events, _) = tokio::sync::broadcast::channel(64);
    let source = Source::new(runtime.clone(), events);
    let env: HashMap<String, String> =
        [("MUSTER_TEST_TOKEN".to_owned(), "do-not-persist".to_owned())]
            .into_iter()
            .collect();
    source
        .create(cwd.path().to_str().unwrap(), "codex", "create-env", &env)
        .await
        .unwrap();
    source.shutdown();

    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir.path()).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            let bytes = std::fs::read(&path).unwrap();
            if String::from_utf8_lossy(&bytes).contains("do-not-persist") {
                found.push(path);
            }
        }
    }
    assert!(
        found.is_empty(),
        "a session credential reached the journal: {found:?}"
    );
}

/// Seed the deployed schema and opaque IDs independently of the current create path.
#[tokio::test]
async fn opens_a_pre_cutover_session_and_expires_its_old_prompt() {
    use rusqlite::{Connection, params};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let db = Connection::open(dir.path().join("sessions.db")).unwrap();
    db.execute_batch(
        "
        CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
        CREATE TABLE sessions (id TEXT PRIMARY KEY, data TEXT NOT NULL);
        CREATE TABLE items (session TEXT, id TEXT, seq INTEGER PRIMARY KEY AUTOINCREMENT,
                            revision INTEGER, observed INTEGER, body TEXT, UNIQUE(session,id));
        INSERT INTO meta VALUES ('runtime', 'host-a');
    ",
    )
    .unwrap();
    db.execute(
        "INSERT INTO sessions VALUES ('cli-a', ?)",
        [json!({
            "id":"cli-a", "agent":"codex", "cwd":cwd.path(), "provider_id":"thread-1",
            "generation":"old-child", "turn":"turn-1", "state":"running"
        })
        .to_string()],
    )
    .unwrap();
    for (id, body) in [
        (
            "message",
            json!({"kind":"message","role":"assistant","blocks":[{"type":"text","text":"Prior turn"}]}),
        ),
        (
            "question",
            json!({"kind":"approval","generation":"old-child","resolution":{"state":"pending"}}),
        ),
    ] {
        db.execute(
            "INSERT INTO items(session,id,revision,observed,body) VALUES ('cli-a',?,1,1000,?)",
            params![id, body.to_string()],
        )
        .unwrap();
    }
    drop(db);
    // The prior turn saved its thread (the fixture refuses to resume one
    // that never had a turn, as Codex does).
    std::fs::write(cwd.path().join("codex-thread-saved"), "").unwrap();

    let runtime = NativeRuntime::with_programs(dir.path(), programs()).unwrap();
    let (events, _) = tokio::sync::broadcast::channel(32);
    let source = Source::new(runtime, events);
    source.discover().await.unwrap();
    // A turn journaled as running by an earlier daemon has no child here:
    // it does not hold back an automatic update (ADR 0021).
    assert_eq!(source.running_turns(), 0);
    let id = "orca:686f73742d61:636c692d61";
    let page = source
        .history(&AgentMessagesRequest {
            session: id.into(),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(page.messages.iter().any(|m| m.text == "Prior turn"));
    assert!(source.pending(id).is_empty());
    assert_eq!(source.session_provider(id).as_deref(), Some("codex-cli"));
    source
        .operation(id, "after-upgrade", Action::Send("Continue".into()))
        .await
        .unwrap();
    wait_prompt(&source, id).await;
    // The live child's turn waits on the prompt: an update would stop it.
    assert_eq!(source.running_turns(), 1);
    let requests = std::fs::read_to_string(cwd.path().join("provider-requests.jsonl")).unwrap();
    assert!(requests.contains("thread/resume"));
    assert!(!requests.contains("thread/start"));
    source.shutdown();
}

fn git(dir: &std::path::Path, args: &[&str]) -> String {
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.com",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

/// A repository with one commit, as a caller's project checkout.
fn repository() -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    git(repo.path(), &["init", "-q"]);
    std::fs::write(repo.path().join("README.md"), "fixture\n").unwrap();
    git(repo.path(), &["add", "README.md"]);
    git(repo.path(), &["commit", "-q", "-m", "fixture"]);
    repo
}

async fn reported_argv(cwd: &std::path::Path) -> Vec<String> {
    let log = cwd.join("provider-requests.jsonl");
    for _ in 0..100 {
        if let Ok(text) = std::fs::read_to_string(&log) {
            let argv = text
                .lines()
                .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
                .find_map(|frame| frame.get("argv").cloned());
            if let Some(argv) = argv {
                return serde_json::from_value(argv).unwrap();
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the fixture did not report its arguments")
}

/// The Tusk-style create: a Claude session in auto mode, in a worktree of the
/// project, with that worktree trusted in Claude's own config.
#[tokio::test]
async fn a_claude_session_opens_in_a_trusted_worktree_in_auto_mode() {
    let dir = tempfile::tempdir().unwrap();
    let repo = repository();
    let config = tempfile::tempdir().unwrap();
    std::fs::write(
        config.path().join(".claude.json"),
        "{\n  \"numStartups\": 7,\n  \"projects\": {}\n}\n",
    )
    .unwrap();
    let runtime = NativeRuntime::with_programs(dir.path(), programs()).unwrap();
    let (events, _) = tokio::sync::broadcast::channel(64);
    let source = Source::new(runtime.clone(), events);
    let env: HashMap<String, String> = [(
        "CLAUDE_CONFIG_DIR".to_owned(),
        config.path().to_str().unwrap().to_owned(),
    )]
    .into_iter()
    .collect();
    let options = CreateOptions {
        permission_mode: "auto".into(),
        worktree: "pr-demo-7".into(),
        trust: true,
        ..Default::default()
    };
    let repo_path = repo.path().to_str().unwrap();
    let id = source
        .create_with(repo_path, "claude", "create-pr", &env, &options)
        .await
        .unwrap();

    let main = std::fs::canonicalize(repo.path()).unwrap();
    let worktree = main.join(".claude/worktrees/pr-demo-7");
    let cwd = source.session(&id).unwrap().cwd;
    assert_eq!(cwd, worktree.to_str().unwrap());
    assert!(git(&main, &["worktree", "list", "--porcelain"]).contains(&cwd));
    assert_eq!(
        git(&worktree, &["rev-parse", "HEAD"]),
        git(&main, &["rev-parse", "HEAD"])
    );
    // The main checkout stays clean: the worktrees are excluded locally.
    assert!(git(&main, &["status", "--porcelain"]).is_empty());
    let exclude = std::fs::read_to_string(main.join(".git/info/exclude")).unwrap();
    assert!(exclude.lines().any(|line| line == "/.claude/worktrees/"));

    // Trusted in the session's Claude config, everything else kept.
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(config.path().join(".claude.json")).unwrap())
            .unwrap();
    assert_eq!(saved["projects"][&cwd]["hasTrustDialogAccepted"], true);
    assert_eq!(saved["numStartups"], 7);
    assert!(!config.path().join(".claude.json.lock").exists());

    // Claude starts in auto mode, in the worktree.
    source
        .operation(&id, "send-pr", Action::Send("hello".into()))
        .await
        .unwrap();
    let argv = reported_argv(&worktree).await;
    let mode = argv.iter().position(|a| a == "--permission-mode").unwrap();
    assert_eq!(argv[mode + 1], "auto");

    // A replay answers with the same session; the same operation asking for
    // something else is refused.
    assert_eq!(
        source
            .create_with(repo_path, "claude", "create-pr", &env, &options)
            .await
            .unwrap(),
        id
    );
    let default_mode = CreateOptions {
        permission_mode: String::new(),
        ..options.clone()
    };
    assert!(
        source
            .create_with(repo_path, "claude", "create-pr", &env, &default_mode)
            .await
            .is_err()
    );
    // Another session may open the same worktree; it is reused as it is.
    let again = source
        .create_with(repo_path, "claude", "create-pr-2", &env, &options)
        .await
        .unwrap();
    assert_ne!(again, id);
    assert_eq!(source.session(&again).unwrap().cwd, cwd);
    let exclude = std::fs::read_to_string(main.join(".git/info/exclude")).unwrap();
    assert_eq!(
        exclude
            .lines()
            .filter(|line| *line == "/.claude/worktrees/")
            .count(),
        1
    );
    source.shutdown();
}

#[tokio::test]
async fn options_that_do_not_apply_are_refused_before_anything_is_made() {
    let dir = tempfile::tempdir().unwrap();
    let repo = repository();
    let plain = tempfile::tempdir().unwrap();
    let runtime = NativeRuntime::with_programs(dir.path(), programs()).unwrap();
    let (events, _) = tokio::sync::broadcast::channel(64);
    let source = Source::new(runtime.clone(), events);
    let repo_path = repo.path().to_str().unwrap();
    let refused = [
        (
            "codex",
            CreateOptions {
                permission_mode: "auto".into(),
                ..Default::default()
            },
            repo_path,
        ),
        (
            "codex",
            CreateOptions {
                trust: true,
                ..Default::default()
            },
            repo_path,
        ),
        (
            "claude",
            CreateOptions {
                permission_mode: "bypassPermissions".into(),
                ..Default::default()
            },
            repo_path,
        ),
        (
            "claude",
            CreateOptions {
                permission_mode: "dontAsk".into(),
                ..Default::default()
            },
            repo_path,
        ),
        (
            "claude",
            CreateOptions {
                worktree: "../escape".into(),
                ..Default::default()
            },
            repo_path,
        ),
        (
            "claude",
            CreateOptions {
                worktree: "pr-1".into(),
                ..Default::default()
            },
            plain.path().to_str().unwrap(),
        ),
    ];
    for (index, (agent, options, directory)) in refused.iter().enumerate() {
        let op = format!("refused-{index}");
        assert!(
            source
                .create_with(directory, agent, &op, &HashMap::new(), options)
                .await
                .is_err(),
            "{agent} {options:?} in {directory}"
        );
    }
    assert!(source.list().is_empty());
    assert!(!repo.path().join(".claude").exists());

    // A directory squatting on the worktree path is not taken over.
    std::fs::create_dir_all(repo.path().join(".claude/worktrees/pr-2")).unwrap();
    let squatted = CreateOptions {
        worktree: "pr-2".into(),
        ..Default::default()
    };
    assert!(
        source
            .create_with(repo_path, "claude", "squatted", &HashMap::new(), &squatted)
            .await
            .is_err()
    );
    source.shutdown();
}

use muster_agent::cli::runtime::gateway;
struct FixtureIssuer;
#[async_trait::async_trait]
impl gateway::Broker for FixtureIssuer {
    async fn acquire(
        &self,
        _: &str,
        b: &gateway::Binding,
        home: PathBuf,
    ) -> Result<gateway::Launch, muster_agent::Error> {
        gateway::Launch::new(
            home,
            b.alias().into(),
            "http://127.0.0.1:1234".into(),
            "fixture-token".into(),
            Default::default(),
            |_| {},
        )
    }
}

#[tokio::test]
async fn managed_children_keep_their_profiles_and_model_after_restart() {
    for agent in ["codex", "claude"] {
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let directory = cwd.path().to_str().unwrap();
        let options = CreateOptions {
            binding: Some(gateway::Binding {
                version: "example/coding.1".into(),
                caller: "local".into(),
            }),
            ..Default::default()
        };
        let env = HashMap::new();
        let mut id = String::new();
        let mut profile = PathBuf::new();
        for resume in [false, true] {
            let runtime = NativeRuntime::with_programs(journal.path(), programs()).unwrap();
            let (events, _) = tokio::sync::broadcast::channel(64);
            assert!(
                runtime
                    .broker
                    .set(std::sync::Arc::new(FixtureIssuer))
                    .is_ok()
            );
            let source = Source::new(runtime, events);
            if resume {
                source.discover().await.unwrap();
            } else {
                id = source
                    .create_with(directory, agent, "create", &env, &options)
                    .await
                    .unwrap();
                assert!(
                    source
                        .create(directory, agent, "create", &env)
                        .await
                        .is_err()
                );
            }
            source
                .operation(
                    &id,
                    if resume { "second" } else { "first" },
                    Action::Send("hello".into()),
                )
                .await
                .unwrap();
            wait_prompt(&source, &id).await;
            let log = cwd.path().join("provider-requests.jsonl");
            let frames: Vec<serde_json::Value> = std::fs::read_to_string(&log)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect();
            let observed = frames.iter().find(|f| f.get("profile").is_some()).unwrap();
            let home = PathBuf::from(observed["profile"].as_str().unwrap());
            assert!(
                home.is_dir()
                    && home.starts_with(journal.path().canonicalize().unwrap().join("gateway"))
            );
            if resume {
                assert_eq!(profile, home);
            }
            profile = home;
            assert_eq!(observed["has_oauth"], false);
            assert_eq!(observed["has_openai_key"], false);
            let argv = frames.iter().find_map(|f| f["argv"].as_array()).unwrap();
            if agent == "claude" {
                assert_eq!(observed["gateway_key"], true);
                assert!(
                    observed["base"]
                        .as_str()
                        .unwrap()
                        .starts_with("http://127.0.0.1:")
                );
                assert!(argv.iter().any(|s| s == "--bare"));
                assert!(
                    argv.windows(2)
                        .any(|s| s[0] == "--model" && s[1] == "example/coding")
                );
            } else {
                assert!(argv.iter().any(|s| {
                    s.as_str().is_some_and(|arg| {
                        arg.contains("requires_openai_auth=false")
                            && arg.contains("http://127.0.0.1:")
                    })
                }));
                let method = if resume {
                    "thread/resume"
                } else {
                    "thread/start"
                };
                let frame = frames.iter().find(|f| f["method"] == method).unwrap();
                assert_eq!(frame["params"]["modelProvider"], "muster");
                assert_eq!(frame["params"]["model"], "example/coding");
            }
            source.shutdown();
            drop(source);
            tokio::time::sleep(Duration::from_millis(150)).await;
            std::fs::remove_file(log).unwrap();
        }
    }
}

fn frames(cwd: &std::path::Path) -> Vec<serde_json::Value> {
    std::fs::read_to_string(cwd.join("provider-requests.jsonl"))
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// ADR 0010: a CLI session lists its CLI's own models, journals a choice
/// by name, and runs the next turn — also after a restart — with it.
#[tokio::test]
async fn cli_model_and_effort_are_chosen_journaled_and_applied() {
    for agent in ["codex", "claude"] {
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let directory = cwd.path().to_str().unwrap();
        let mut id = String::new();
        for restart in [false, true] {
            let runtime = NativeRuntime::with_programs(journal.path(), programs()).unwrap();
            let (events, _) = tokio::sync::broadcast::channel(64);
            let source = Source::new(runtime, events);
            if restart {
                source.discover().await.unwrap();
            } else {
                id = source
                    .create(directory, agent, "create", &HashMap::new())
                    .await
                    .unwrap();
                let shown = source.model_options(&id, None).await.unwrap();
                assert_eq!(shown.session, id);
                let names: Vec<_> = shown.models.iter().map(|m| m.name.as_str()).collect();
                let default = if agent == "codex" {
                    "Model A"
                } else {
                    "Default (recommended)"
                };
                assert_eq!(names, [default, "Model B"], "{agent}");
                assert!(shown.models[0].selected && !shown.models[1].selected);
                assert!(!shown.model_fixed);
                assert!(
                    source
                        .model_options(&id, Some(("Model Z", "")))
                        .await
                        .is_err()
                );
                // An effort the chosen model does not offer is refused
                // before anything is written.
                assert!(
                    source
                        .model_options(&id, Some(("Model B", "Low")))
                        .await
                        .is_err()
                );
                let chosen = source
                    .model_options(&id, Some(("Model B", "High")))
                    .await
                    .unwrap();
                assert!(chosen.models[1].selected, "{agent}");
                assert_eq!(chosen.effort, "High");
                assert_eq!(
                    chosen
                        .efforts
                        .iter()
                        .map(|e| e.name.as_str())
                        .collect::<Vec<_>>(),
                    ["Medium", "High"]
                );
            }
            // After a restart the journal still names the choice.
            let shown = source.model_options(&id, None).await.unwrap();
            assert!(shown.models[1].selected, "{agent} restart={restart}");
            assert_eq!(shown.effort, "High", "{agent} restart={restart}");
            source
                .operation(
                    &id,
                    if restart { "second" } else { "first" },
                    Action::Send("hello".into()),
                )
                .await
                .unwrap();
            wait_prompt(&source, &id).await;
            let frames = frames(cwd.path());
            if agent == "codex" {
                let turn = frames
                    .iter()
                    .rev()
                    .find(|f| f["method"] == "turn/start")
                    .unwrap();
                assert_eq!(turn["params"]["model"], "model-b");
                assert_eq!(turn["params"]["effort"], "high");
            } else if restart {
                let argv = frames.iter().find_map(|f| f["argv"].as_array()).unwrap();
                assert!(
                    argv.windows(2)
                        .any(|s| s[0] == "--model" && s[1] == "model-b")
                );
                assert!(
                    argv.windows(2)
                        .any(|s| s[0] == "--effort" && s[1] == "high")
                );
            } else {
                let request = |subtype: &str| {
                    frames
                        .iter()
                        .find(|f| f["request"]["subtype"] == subtype)
                        .cloned()
                        .unwrap()
                };
                assert_eq!(request("set_model")["request"]["model"], "model-b");
                assert_eq!(
                    request("apply_flag_settings")["request"]["settings"]["effortLevel"],
                    "high"
                );
            }
            source.shutdown();
            drop(source);
            tokio::time::sleep(Duration::from_millis(150)).await;
            let _ = std::fs::remove_file(cwd.path().join("provider-requests.jsonl"));
        }
    }
}

/// A managed session's model is fixed at creation (ADR 0008): it is shown
/// read-only and a choice is refused without starting the child.
#[tokio::test]
async fn a_managed_sessions_model_is_shown_fixed() {
    let journal = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let runtime = NativeRuntime::with_programs(journal.path(), programs()).unwrap();
    let (events, _) = tokio::sync::broadcast::channel(64);
    let source = Source::new(runtime, events);
    let options = CreateOptions {
        binding: Some(gateway::Binding {
            version: "example/coding.1".into(),
            caller: "local".into(),
        }),
        ..Default::default()
    };
    let id = source
        .create_with(
            cwd.path().to_str().unwrap(),
            "codex",
            "create",
            &HashMap::new(),
            &options,
        )
        .await
        .unwrap();
    let shown = source.model_options(&id, None).await.unwrap();
    assert!(shown.model_fixed);
    assert_eq!(shown.models.len(), 1);
    assert_eq!(shown.models[0].name, "example/coding");
    assert!(shown.models[0].selected);
    assert!(
        source
            .model_options(&id, Some(("Model B", "")))
            .await
            .is_err()
    );
    assert!(frames(cwd.path()).is_empty(), "no child was started");
    source.shutdown();
}

/// ADR 0010: Codex saves a thread only with its first turn, so reading a
/// new session's options must not start one that a restart could never
/// resume. Before the first send the configuration names the model.
#[tokio::test]
async fn reading_options_never_starts_a_codex_thread() {
    let journal = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let mut id = String::new();
    for restart in [false, true] {
        let runtime = NativeRuntime::with_programs(journal.path(), programs()).unwrap();
        let (events, _) = tokio::sync::broadcast::channel(64);
        let source = Source::new(runtime, events);
        if restart {
            source.discover().await.unwrap();
            source
                .operation(&id, "first", Action::Send("hello".into()))
                .await
                .unwrap();
            wait_prompt(&source, &id).await;
        } else {
            id = source
                .create(
                    cwd.path().to_str().unwrap(),
                    "codex",
                    "create",
                    &HashMap::new(),
                )
                .await
                .unwrap();
            let shown = source.model_options(&id, None).await.unwrap();
            assert!(shown.models[0].selected);
            assert_eq!(shown.effort, "Low");
        }
        let methods: Vec<String> = frames(cwd.path())
            .iter()
            .filter_map(|f| f["method"].as_str().map(str::to_owned))
            .collect();
        if restart {
            assert!(methods.contains(&"thread/start".to_owned()), "{methods:?}");
            assert!(
                !methods.contains(&"thread/resume".to_owned()),
                "{methods:?}"
            );
        } else {
            assert!(methods.contains(&"config/read".to_owned()), "{methods:?}");
            assert!(
                !methods.iter().any(|m| m.starts_with("thread/")),
                "{methods:?}"
            );
        }
        source.shutdown();
        drop(source);
        tokio::time::sleep(Duration::from_millis(150)).await;
        let _ = std::fs::remove_file(cwd.path().join("provider-requests.jsonl"));
    }
}

/// ADR 0010: switching to a model that lacks the current effort replaces
/// the effort in the journal and in the CLI, so the next turn runs the one
/// shown: Codex's default for the model, else the nearest lower level.
#[tokio::test]
async fn a_model_change_replaces_an_effort_the_new_model_lacks() {
    for agent in ["codex", "claude"] {
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let runtime = NativeRuntime::with_programs(journal.path(), programs()).unwrap();
        let (events, _) = tokio::sync::broadcast::channel(64);
        let source = Source::new(runtime, events);
        let id = source
            .create(
                cwd.path().to_str().unwrap(),
                agent,
                "create",
                &HashMap::new(),
            )
            .await
            .unwrap();
        let first = if agent == "codex" {
            "Model A"
        } else {
            "Default (recommended)"
        };
        let low = source
            .model_options(&id, Some((first, "Low")))
            .await
            .unwrap();
        assert_eq!(low.effort, "Low", "{agent}");
        // Model B offers medium and high only.
        let switched = source
            .model_options(&id, Some(("Model B", "")))
            .await
            .unwrap();
        assert!(switched.models[1].selected, "{agent}");
        assert_eq!(switched.effort, "Medium", "{agent}");
        source
            .operation(&id, "first", Action::Send("hello".into()))
            .await
            .unwrap();
        wait_prompt(&source, &id).await;
        let frames = frames(cwd.path());
        if agent == "codex" {
            let turn = frames.iter().find(|f| f["method"] == "turn/start").unwrap();
            assert_eq!(turn["params"]["model"], "model-b");
            assert_eq!(turn["params"]["effort"], "medium");
        } else {
            let applied: Vec<_> = frames
                .iter()
                .filter(|f| f["request"]["subtype"] == "apply_flag_settings")
                .map(|f| f["request"]["settings"]["effortLevel"].clone())
                .collect();
            assert_eq!(applied, ["low", "medium"]);
        }
        // The journal agrees: read again, the same effort is shown.
        let again = source.model_options(&id, None).await.unwrap();
        assert_eq!(again.effort, "Medium", "{agent}");
        source.shutdown();
    }
}

/// ADR 0010: a watched CLI session shows the CLI's own suggestion after a
/// completed turn (Codex `thread/sample`, Claude `--prompt-suggestions`);
/// a send takes it away, and a Claude child nobody watches pauses them.
#[tokio::test]
async fn a_watched_cli_session_gets_the_clis_own_suggestion() {
    for agent in ["codex", "claude"] {
        let dir = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let runtime = NativeRuntime::with_programs(dir.path(), programs()).unwrap();
        let (events, _) = tokio::sync::broadcast::channel(64);
        let source = Source::new(runtime.clone(), events);
        let id = source
            .create(
                cwd.path().to_str().unwrap(),
                agent,
                "create",
                &HashMap::new(),
            )
            .await
            .unwrap();
        source.watch(std::slice::from_ref(&id));
        source
            .operation(&id, "send-one", Action::Send("hello".into()))
            .await
            .unwrap();
        let prompt = wait_prompt(&source, &id).await;
        source
            .operation(
                &id,
                "approve",
                Action::Respond {
                    interaction: prompt.id,
                    option: "Allow once".into(),
                },
            )
            .await
            .unwrap();
        let deadline = std::time::Instant::now() + SETTLE;
        let row = loop {
            source.refresh(&id).await.unwrap();
            let row = source.session(&id).unwrap();
            if row.composer_suggestion_state == "ready" {
                break row;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{agent}: no suggestion"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        assert_eq!(row.composer_suggestion, "Run the fixture tests", "{agent}");
        assert_eq!(row.state, "idle");
        let logged = frames(cwd.path());
        let argv = logged.iter().find_map(|f| f["argv"].as_array()).unwrap();
        if agent == "claude" {
            assert!(argv.iter().any(|a| a == "--prompt-suggestions"));
        } else {
            // The sample's usage is not the user's turn.
            let history = source
                .history(&AgentMessagesRequest {
                    session: id.clone(),
                    ..Default::default()
                })
                .await
                .unwrap();
            assert!(
                history
                    .messages
                    .iter()
                    .filter_map(|m| m.usage.as_ref())
                    .all(|u| u.input_tokens != 999),
                "{agent}"
            );
        }
        // Nobody watches any more: Claude's child stops asking.
        source.watch(&[]);
        if agent == "claude" {
            let deadline = std::time::Instant::now() + SETTLE;
            while !frames(cwd.path()).iter().any(|f| {
                f["request"]["subtype"] == "set_prompt_suggestions_paused"
                    && f["request"]["paused"] == true
            }) {
                assert!(std::time::Instant::now() < deadline, "not paused");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
        // A send makes it stale at once.
        source
            .operation(&id, "send-two", Action::Send("again".into()))
            .await
            .unwrap();
        source.refresh(&id).await.unwrap();
        let row = source.session(&id).unwrap();
        assert_eq!(row.composer_suggestion, "", "{agent}");
        runtime.shutdown();
    }
}

/// ADR 0005: two event subscribers and repeated snapshot reads use one
/// host journal. The test provider records every frame it receives.
#[tokio::test]
async fn thirty_viewer_switches_and_racing_answers_use_one_codex_turn() {
    let journal = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let runtime = NativeRuntime::with_programs(journal.path(), programs()).unwrap();
    let (events, _) = tokio::sync::broadcast::channel(512);
    let source = Source::new(runtime, events.clone());
    let id = source
        .create(
            cwd.path().to_str().unwrap(),
            "codex",
            "create",
            &HashMap::new(),
        )
        .await
        .unwrap();
    source.watch(std::slice::from_ref(&id));
    source
        .operation(&id, "send", Action::Send("question".into()))
        .await
        .unwrap();
    let prompt = wait_prompt(&source, &id).await;
    let mut first = events.subscribe();
    for _ in 0..30 {
        let second = events.subscribe();
        drop(first);
        source.watch(&[]);
        source.watch(std::slice::from_ref(&id));
        let page = source
            .history(&AgentMessagesRequest {
                session: id.clone(),
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(page.messages.iter().filter(|m| m.role == "user").count(), 1);
        assert_eq!(source.pending(&id), std::slice::from_ref(&prompt));
        first = second;
    }
    let mut second = events.subscribe();
    let reply = || Action::Answers {
        interaction: prompt.id.clone(),
        answers: vec![muster_proto::v1::QuestionAnswer {
            question_id: prompt.questions[0].id.clone(),
            option_ids: vec!["0".into()],
            text: String::new(),
        }],
    };
    let (a, b) = tokio::join!(
        source.operation(&id, "a", reply()),
        source.operation(&id, "b", reply())
    );
    assert_ne!(a.is_ok(), b.is_ok());
    wait_turn(&source, &id, "Turn: completed").await;
    for rx in [&mut first, &mut second] {
        let mut resolved = 0;
        while let Ok(event) = rx.try_recv() {
            if matches!(event, muster_agent::Event::InteractionResolved {session,interaction} if session==id && interaction==prompt.id)
            {
                resolved += 1;
            }
        }
        assert_eq!(resolved, 1);
    }
    assert!(source.pending(&id).is_empty());
    let sent = frames(cwd.path());
    for method in ["thread/start", "turn/start"] {
        assert_eq!(sent.iter().filter(|f| f["method"] == method).count(), 1);
    }
    assert!(!sent.iter().any(|f| f["method"] == "thread/resume"));
    assert_eq!(
        sent.iter()
            .filter(|f| f["result"]["answers"].is_object())
            .count(),
        1
    );
    source.shutdown();
}

/// A Claude CLI request stays on the original child across a viewer
/// handoff. The peer used by Claude Desktop is a different transport.
#[tokio::test]
async fn claude_stdio_handoff_delivers_each_explicit_decision_once() {
    use muster_proto::v1::QuestionAnswer;
    use serde_json::json;
    for action in ["Allow once", "Deny", "two questions"] {
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let runtime = NativeRuntime::with_programs(journal.path(), programs()).unwrap();
        let (events, _) = tokio::sync::broadcast::channel(64);
        let source = Source::new(runtime, events.clone());
        let id = source
            .create(
                cwd.path().to_str().unwrap(),
                "claude",
                "new",
                &HashMap::new(),
            )
            .await
            .unwrap();
        let first = events.subscribe();
        source.watch(std::slice::from_ref(&id));
        source
            .operation(&id, "send", Action::Send(action.into()))
            .await
            .unwrap();
        let card = wait_prompt(&source, &id).await;
        drop(first);
        source.watch(&[]);
        let _second = events.subscribe();
        source.watch(std::slice::from_ref(&id));
        source.refresh(&id).await.unwrap();
        assert_eq!(source.pending(&id), std::slice::from_ref(&card));
        let reply = || {
            if action == "two questions" {
                assert_eq!(card.questions.len(), 2);
                Action::Answers {
                    interaction: card.id.clone(),
                    answers: vec![
                        QuestionAnswer {
                            question_id: card.questions[1].id.clone(),
                            option_ids: vec!["0".into(), "1".into()],
                            ..Default::default()
                        },
                        QuestionAnswer {
                            question_id: card.questions[0].id.clone(),
                            option_ids: vec!["0".into()],
                            ..Default::default()
                        },
                    ],
                }
            } else {
                Action::Respond {
                    interaction: card.id.clone(),
                    option: action.into(),
                }
            }
        };
        let (left, right) = tokio::join!(
            source.operation(&id, "left", reply()),
            source.operation(&id, "right", reply())
        );
        assert_ne!(left.is_ok(), right.is_ok(), "{action}");
        wait_turn(&source, &id, "Turn: completed").await;
        let frames = frames(cwd.path());
        let launches: Vec<_> = frames.iter().filter_map(|f| f["argv"].as_array()).collect();
        assert_eq!(launches.len(), 1);
        let args = launches[0];
        assert!(
            args.windows(2)
                .any(|w| w[0] == "--permission-prompt-tool" && w[1] == "stdio")
        );
        assert!(!args.iter().any(|v| v == "--resume" || v == "--settings"));
        let replies: Vec<_> = frames
            .iter()
            .filter(|f| f["type"] == "control_response")
            .map(|f| &f["response"])
            .collect();
        assert_eq!(replies.len(), 1);
        let r = replies[0];
        assert_eq!(r["request_id"], "approval-1");
        assert_eq!(r["subtype"], "success");
        let decision = &r["response"];
        assert!(decision.get("updatedPermissions").is_none());
        if action == "two questions" {
            assert_eq!(decision["behavior"], "allow");
            assert_eq!(
                decision["updatedInput"]["questions"]
                    .as_array()
                    .unwrap()
                    .len(),
                2
            );
            assert_eq!(
                decision["updatedInput"]["answers"],
                json!({"Choose mode":"Safe","Choose shapes":"Circle, Square"})
            );
        } else if action == "Allow once" {
            assert_eq!(
                decision,
                &json!({"behavior":"allow","updatedInput":{"command":"echo requested"}})
            );
        } else {
            assert_eq!(decision["behavior"], "deny");
        }
        source.shutdown();
    }
}

#[tokio::test]
async fn old_journal_is_readable_but_never_runs_and_managed_rows_are_hidden_from_old_loaders() {
    let root = tempfile::tempdir().unwrap();
    let cwd = tempfile::tempdir().unwrap();
    let dir = cwd.path().to_str().unwrap();
    let open = || {
        let runtime = NativeRuntime::with_programs(root.path(), programs()).unwrap();
        let (events, _) = tokio::sync::broadcast::channel(32);
        Source::new(runtime, events)
    };
    let source = open();
    let retired = source
        .create(dir, "codex", "old", &HashMap::new())
        .await
        .unwrap();
    let mut options = CreateOptions {
        binding: Some(gateway::Binding {
            version: "alias.1".into(),
            caller: "local".into(),
        }),
        ..Default::default()
    };
    let managed = source
        .create_with(dir, "codex", "new", &HashMap::new(), &options)
        .await
        .unwrap();
    assert!(
        source
            .create_with(
                dir,
                "codex",
                "other",
                &HashMap::from([("OPENAI_API_KEY".into(), "fake".into())]),
                &options
            )
            .await
            .is_err()
    );
    // No child has been launched. Drop the exclusive writer synchronously.
    drop(source);
    let db = rusqlite::Connection::open(root.path().join("sessions.db")).unwrap();
    let rows: i64 = db
        .query_row("SELECT count(*) FROM sessions", [], |r| r.get(0))
        .unwrap();
    assert_eq!(rows, 1);
    db.execute(
        "UPDATE sessions SET data=json_set(data,'$.catboss_model','retired')",
        [],
    )
    .unwrap();
    drop(db);
    let source = open();
    source.discover().await.unwrap();
    assert_eq!(source.runtime().route_counts(), (1, 1));
    assert!(
        source
            .session(&retired)
            .unwrap()
            .title
            .contains("read-only")
    );
    assert!(
        source
            .operation(&retired, "blocked", Action::Send("test".into()))
            .await
            .is_err()
    );
    assert!(!cwd.path().join("provider-requests.jsonl").exists());
    assert_eq!(
        managed,
        source
            .create_with(dir, "codex", "new", &HashMap::new(), &options)
            .await
            .unwrap()
    );
    options.binding.as_mut().unwrap().caller = "other".into();
    assert!(
        source
            .create_with(dir, "codex", "new", &HashMap::new(), &options)
            .await
            .is_err()
    );
    options.binding.as_mut().unwrap().caller = "local".into();
    options.binding.as_mut().unwrap().version = "alias.2".into();
    assert!(
        source
            .create_with(dir, "codex", "new", &HashMap::new(), &options)
            .await
            .is_err()
    );
    source.shutdown();
}
