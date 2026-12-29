//! Optional installed-client contract. The only model is an in-process Chat
//! fixture. No account, live provider, CatBoss configuration or user workspace.
#![cfg(unix)]
use bytes::Bytes;
use futures_util::{TryStreamExt, stream};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{Request, Response, body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use muster_llm::wire::{self, Protocol};
use serde_json::{Value, json};
use std::{
    io,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{net::TcpListener, process::Command};

struct Fixture {
    kind: Protocol,
    cwd: PathBuf,
    requests: AtomicUsize,
    marker: String,
    token: String,
}

impl Fixture {
    async fn serve(&self, request: Request<Incoming>) -> io::Result<Response<Full<Bytes>>> {
        if request.uri().path() != self.kind.path() || request.method() != "POST" {
            eprintln!("unexpected endpoint {}", request.uri().path());
            return Ok(Response::builder()
                .status(404)
                .body(Full::default())
                .unwrap());
        }
        if !request
            .headers()
            .get("authorization")
            .and_then(|h| h.to_str().ok())
            .is_some_and(|v| v.strip_prefix("Bearer ") == Some(&self.token))
            && !request
                .headers()
                .get("x-api-key")
                .is_some_and(|h| h.as_bytes() == self.token.as_bytes())
        {
            return Ok(Response::builder()
                .status(401)
                .body(Full::default())
                .unwrap());
        }
        let body: Value = serde_json::from_slice(
            &Limited::new(request.into_body(), 4 << 20)
                .collect()
                .await
                .map_err(|_| io::Error::other("body"))?
                .to_bytes(),
        )?;
        let (chat, reply) = wire::prepare(self.kind, Protocol::Chat, body, "fixture-chat", false)
            .map_err(io::Error::other)?;
        let n = self.requests.fetch_add(1, Ordering::SeqCst);
        let tools = chat["tools"]
            .as_array()
            .ok_or_else(|| io::Error::other("no tools"))?;
        let names: Vec<_> = tools
            .iter()
            .filter_map(|t| t["function"]["name"].as_str())
            .collect();
        let (delta, finish) = if n == 0 {
            let (name, args) = match self.kind {
                Protocol::Messages => ("Read", json!({"file_path":self.cwd.join("proof.txt")})),
                _ => {
                    let name = names
                        .iter()
                        .find(|n| n.ends_with("exec_command") || n.ends_with("shell_command"))
                        .unwrap_or_else(|| panic!("no read tool in {names:?}"));
                    let args = if name.ends_with("exec_command") {
                        json!({"cmd":"cat proof.txt","login":false})
                    } else {
                        json!({"command":"cat proof.txt","login":false})
                    };
                    (*name, args)
                }
            };
            assert!(names.contains(&name));
            (
                json!({"role":"assistant","tool_calls":[{"id":"call_fixture","type":"function","index":0,"function":{"name":name,"arguments":args.to_string()}}]}),
                "tool_calls",
            )
        } else {
            assert_eq!(n, 1);
            let tool = chat["messages"]
                .as_array()
                .unwrap()
                .iter()
                .find(|m| m["role"] == "tool" && m["tool_call_id"] == "call_fixture")
                .expect("tool result missing");
            assert!(
                tool["content"].to_string().contains(&self.marker),
                "CLI did not read the random file marker"
            );
            (json!({"role":"assistant","content":"GATEWAY_OK"}), "stop")
        };
        let bytes = if chat["stream"] == true {
            let chunk = |delta: Value, reason: Value| {
                format!(
                    "data: {}\n\n",
                    json!({"id":format!("chatcmpl-{n}"),"object":"chat.completion.chunk","created":1,"model":"fixture-chat","choices":[{"index":0,"delta":delta,"finish_reason":reason}]})
                )
            };
            let data =
                chunk(delta, Value::Null) + &chunk(json!({}), json!(finish)) + "data: [DONE]\n\n";
            let chunks = stream::iter(
                data.as_bytes()
                    .chunks(19)
                    .map(|b| Ok(Bytes::copy_from_slice(b)))
                    .collect::<Vec<_>>(),
            );
            reply.events(chunks).try_collect::<Vec<_>>().await?.concat()
        } else {
            let result=reply.value(json!({"id":format!("chatcmpl-{n}"),"model":"fixture-chat","choices":[{"index":0,"message":delta,"finish_reason":finish}],"usage":{"prompt_tokens":10,"completion_tokens":4}})).map_err(io::Error::other)?;
            serde_json::to_vec(&result)?
        };
        Ok(Response::builder()
            .header(
                "content-type",
                if chat["stream"] == true {
                    "text/event-stream"
                } else {
                    "application/json"
                },
            )
            .body(Full::new(bytes.into()))
            .unwrap())
    }
}

async fn run(kind: Protocol) {
    let home = tempfile::tempdir().unwrap();
    let cwd = home.path().canonicalize().unwrap();
    let fixture = Arc::new(Fixture {
        kind,
        cwd: cwd.clone(),
        marker: format!("{:032x}", rand::random::<u128>()),
        token: format!("fixture-{:032x}", rand::random::<u128>()),
        requests: AtomicUsize::new(0),
    });
    std::fs::write(cwd.join("proof.txt"), &fixture.marker).unwrap();
    let server = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let root = format!("http://{}", server.local_addr().unwrap());
    let f = fixture.clone();
    let handle = tokio::spawn(async move {
        while let Ok((tcp, _)) = server.accept().await {
            let f = f.clone();
            tokio::spawn(async move {
                let _ = http1::Builder::new()
                    .serve_connection(TokioIo::new(tcp), service_fn(|r| f.serve(r)))
                    .await;
            });
        }
    });
    let codex = kind == Protocol::Responses;
    let mut cmd = Command::new(if codex { "codex" } else { "claude" });
    cmd.current_dir(&cwd)
        .kill_on_drop(true)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", &cwd)
        .env("TMPDIR", &cwd)
        .env("DISABLE_TELEMETRY", "1")
        .env("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1");
    if codex {
        cmd.env("CODEX_HOME",&cwd).env("MUSTER_GATEWAY_TOKEN",&fixture.token)
            .args(["app-server",
            "-c","model_provider=\"muster\"","-c",&format!(r#"model_providers.muster={{name="Muster",base_url="{root}/v1",wire_api="responses",env_key="MUSTER_GATEWAY_TOKEN",requires_openai_auth=false,supports_websockets=false}}"#),
            "-c","cli_auth_credentials_store=\"file\"","-c","web_search=\"disabled\""]);
    } else {
        cmd.env("CLAUDE_CONFIG_DIR", &cwd)
            .env("ANTHROPIC_BASE_URL", &root)
            .env("ANTHROPIC_API_KEY", &fixture.token)
            .args([
                "--bare",
                "--setting-sources",
                "",
                "--model",
                "fixture-chat",
                "--no-session-persistence",
                "--tools",
                "Read",
                "--allowedTools",
                "Read",
                "-p",
            ]);
    }
    tokio::time::timeout(Duration::from_secs(45), async {
        if codex {
            app_server(cmd).await;
        } else {
            let result = cmd
                .arg("Read proof.txt and report the test result.")
                .output()
                .await
                .unwrap();
            assert!(
                result.status.success()
                    && String::from_utf8_lossy(&result.stdout).contains("GATEWAY_OK"),
                "Claude failed, status {}",
                result.status
            );
        }
    })
    .await
    .expect("CLI timeout");
    handle.abort();
    assert_eq!(fixture.requests.load(Ordering::SeqCst), 2);
}
#[tokio::test]
#[ignore = "needs installed Codex"]
async fn codex_tool_round_trip() {
    run(Protocol::Responses).await
}
#[tokio::test]
#[ignore = "needs installed Claude Code"]
async fn claude_tool_round_trip() {
    run(Protocol::Messages).await
}

async fn app_server(mut cmd: Command) {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    async fn send(w: &mut tokio::process::ChildStdin, obj: Value) {
        w.write_all(format!("{obj}\n").as_bytes()).await.unwrap();
    }
    send(&mut input,json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"muster","version":"0.1.0"},"capabilities":{"experimentalApi":true}}})).await;
    let mut answer = String::new();
    while let Some(line) = lines.next_line().await.unwrap() {
        let v: Value = serde_json::from_str(&line).unwrap();
        assert!(
            v.get("error").is_none(),
            "app-server refused request {:?}",
            v["id"]
        );
        if v["id"] == 1 {
            send(&mut input, json!({"method":"initialized","params":{}})).await;
            send(&mut input,json!({"id":2,"method":"thread/start","params":{
                "modelProvider":"muster","model":"fixture-chat","approvalPolicy":"never","sandbox":"read-only","ephemeral":true}})).await;
        } else if v["id"] == 2 {
            send(&mut input,json!({"id":3,"method":"turn/start","params":{"threadId":v["result"]["thread"]["id"],"input":[{"type":"text","text":"Read proof.txt and report the test result."}]}})).await;
        } else if v["method"] == "item/agentMessage/delta" {
            answer.push_str(v["params"]["delta"].as_str().unwrap());
        } else if v["method"] == "turn/completed" {
            assert_eq!(v["params"]["turn"]["status"], "completed");
            assert_eq!(answer, "GATEWAY_OK");
            child.kill().await.unwrap();
            return;
        }
    }
    panic!("app-server exited before turn completion")
}
