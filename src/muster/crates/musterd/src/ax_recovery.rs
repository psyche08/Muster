//! One model turn through the same short-lived gateway as the AX add-on.
//! No AX command, bearer credential, user text or app id in the prompt.
use super::{Daemon, ax_agent};
use muster_agent::ax_recovery::{Advisor, Request, Run, Tool};
use muster_proto::v1::AxAgentSession;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct Cooldown(Mutex<std::collections::HashMap<&'static str, Instant>>);
impl Cooldown {
    fn admit(&self, provider: &'static str, now: Instant) -> bool {
        let mut last = self.0.lock().unwrap();
        if last
            .get(provider)
            .is_some_and(|at| now.duration_since(*at) < Duration::from_secs(300))
        {
            return false;
        }
        last.insert(provider, now);
        true
    }
}

struct Native(Weak<Daemon>);
pub(super) fn task(
    daemon: Weak<Daemon>,
    provider: &'static str,
    session: &str,
    background: bool,
) -> Arc<Run> {
    Run::new(Arc::new(Native(daemon)), provider, session, background)
}

struct Session<'a>(&'a Daemon, AxAgentSession);
impl Drop for Session<'_> {
    fn drop(&mut self) {
        self.0.ax_agent.gateway.end(&self.1.token);
    }
}

#[async_trait::async_trait]
impl Advisor for Native {
    async fn choose(&self, request: Request) -> Result<Tool, &'static str> {
        let daemon = self.0.upgrade().ok_or("stopped")?;
        let live = || {
            !daemon.platform().locked()
                && !daemon.covered()
                && daemon.platform().accessibility() == Some(true)
                && daemon.locked_use.writes.clone().try_read_owned().is_ok()
        };
        if !live() {
            return Err("console_or_permission");
        }
        if request.background
            && !daemon
                .ax_agent
                .recovery
                .admit(request.provider, Instant::now())
        {
            return Err("cooldown");
        }
        let session = Session(
            &daemon,
            ax_agent::recovery_session(&daemon)
                .await
                .map_err(|_| "gateway_unavailable")?,
        );
        let result = decide(&session.1, request).await?;
        if !live() {
            return Err("console_changed");
        }
        Ok(result)
    }
}

fn prompt(request: Request) -> String {
    format!(
        "You are the AX recovery agent. Choose one allowed tool for a failed native UI step. Refresh queries the current renderer and resolves controls again. Regions re-reads the complete frame and controls with separate budgets for a large or stalled tree. Form re-reads a structured panel and checks exact grouped labels. Verify checks provider delivery evidence without replay. The normal renderer refresh has already failed. For question panels prefer Form, for scan limits prefer Regions. Receipt means submission may have succeeded and delivery is unknown. For Receipt choose Verify to read existing evidence only. Zero nodes means count unavailable. Reply with just its exact name, or Stop. Provider={} stage={:?} nodes={} background={} tools={:?}",
        request.provider,
        request.stage,
        request.nodes,
        request.background,
        request.stage.tools()
    )
}

async fn body(mut response: reqwest::Response) -> Result<Value, &'static str> {
    if !response.status().is_success() {
        log::warn!("ax_recovery gateway_status={}", response.status().as_u16());
        return Err("http");
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| "body")? {
        if bytes.len() + chunk.len() > 128 * 1024 {
            return Err("size");
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "json")
}

async fn decide(session: &AxAgentSession, request: Request) -> Result<Tool, &'static str> {
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "client")?;
    let call = |method, path: &str| {
        client
            .request(method, format!("{}/v1/{path}", session.base_url))
            .bearer_auth(&session.token)
            .header("anthropic-version", "2023-06-01")
    };
    let model = if session.model.is_empty() {
        let models = body(
            call(reqwest::Method::GET, "models")
                .send()
                .await
                .map_err(|_| "models")?,
        )
        .await?;
        let ids = models["data"]
            .as_array()
            .ok_or("models")?
            .iter()
            .filter_map(|m| m["id"].as_str())
            .filter(|id| !id.is_empty() && muster_agent::ax_agent::checked_model(id).is_ok());
        ids.clone()
            .find(|id| id.contains("flash"))
            .or_else(|| ids.into_iter().next())
            .ok_or("no_model")?
            .to_owned()
    } else {
        session.model.clone()
    };
    let payload = json!({"model":model,"max_tokens":64,"messages":[{"role":"user","content":prompt(request)}]});
    let response = call(reqwest::Method::POST, "messages")
        .header("content-type", "application/json")
        .body(payload.to_string())
        .send()
        .await
        .map_err(|_| "transport")?;
    parse(&body(response).await?, request)
}

fn parse(value: &Value, request: Request) -> Result<Tool, &'static str> {
    let mut texts = value["content"]
        .as_array()
        .ok_or("content")?
        .iter()
        .filter(|v| v["type"] == "text")
        .filter_map(|v| v["text"].as_str());
    let text = texts.next().ok_or("empty")?.trim();
    if texts.next().is_some() {
        return Err("ambiguous");
    }
    request
        .stage
        .tools()
        .iter()
        .copied()
        .find(|t| text == format!("{t:?}"))
        .ok_or("no_allowed_tool")
}

#[cfg(test)]
mod tests {
    use super::*;
    use muster_agent::ax_recovery::Stage;
    // Runs on the target against its installed daemon, using only the
    // add-on's public session API and synthetic, content-free facts.
    #[tokio::test]
    #[ignore = "requires an installed Mac daemon with an AX agent endpoint"]
    async fn installed_ax_recovery_gateway() {
        use std::io::Write;
        use std::process::{Command, Stdio};
        const CLI: &str = "/Applications/Muster.app/Contents/Helpers/muster";
        let out = Command::new(CLI).args(["ax", "session"]).output().unwrap();
        assert!(out.status.success());
        let json: Value = serde_json::from_slice(&out.stdout).unwrap();
        let session = AxAgentSession {
            base_url: json["base_url"].as_str().unwrap().into(),
            token: json["token"].as_str().unwrap().into(),
            model: json["model"].as_str().unwrap().into(),
            ..Default::default()
        };
        assert!(session.base_url.starts_with("http://127.0.0.1:"));
        let mut results = Vec::new();
        for (provider, stage, nodes, expected) in [
            ("claude", Stage::Question, 385, Tool::Form),
            ("codex", Stage::Frame, 4096, Tool::Regions),
            ("claude", Stage::Receipt, 0, Tool::Verify),
        ] {
            let request = Request {
                provider,
                stage,
                nodes,
                background: stage == Stage::Frame,
            };
            let result =
                tokio::time::timeout(Duration::from_secs(10), decide(&session, request)).await;
            println!("stage={stage:?} tool={result:?}");
            results.push((result, expected));
        }
        let mut child = Command::new(CLI)
            .args(["ax", "end-session"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(session.token.as_bytes())
            .unwrap();
        assert!(child.wait().unwrap().success());
        for (result, expected) in results {
            assert_eq!(result.unwrap().unwrap(), expected);
        }
    }
    #[test]
    fn only_exact_offered_tools() {
        let r = Request {
            provider: "claude",
            stage: Stage::Question,
            nodes: 385,
            background: false,
        };
        let answer = |text: &str| parse(&json!({"content":[{"type":"text","text":text}]}), r);
        assert_eq!(answer("Form"), Ok(Tool::Form));
        for bad in ["Verify", "Press", "Form then send", "Stop"] {
            assert!(answer(bad).is_err());
        }
    }
    #[test]
    fn repeated_observations_are_coalesced_per_provider() {
        let c = Cooldown::default();
        let t = Instant::now();
        assert!(c.admit("codex", t));
        for i in 1..=19 {
            assert!(!c.admit("codex", t + Duration::from_secs(i * 15)));
        }
        assert!(c.admit("claude", t));
        assert!(c.admit("codex", t + Duration::from_secs(300)));
    }
}
