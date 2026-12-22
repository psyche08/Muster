//! Project the CLI session journal into Muster's existing native timeline. No HTML,
//! JavaScript renderer or terminal screen scraping crosses the App ABI.
use super::*;

pub(super) fn interaction_id(item: &Value) -> String {
    format!(
        "orca-prompt:{}:{}",
        hex::encode(item["itemId"].as_str().unwrap_or_default()),
        item["revision"].as_u64().unwrap_or(0)
    )
}
pub(super) fn project(
    session: &str,
    items: &[Value],
) -> Result<(Vec<AgentMessage>, Vec<PendingInteraction>), Error> {
    let mut messages = Vec::new();
    let mut pending = Vec::new();
    // Questions asked without waiting stay open until the next message.
    let last_sent = items
        .iter()
        .rposition(|i| i["itemId"].as_str().is_some_and(|k| k.starts_with("user:")));
    for (position, item) in items.iter().enumerate() {
        let key = string(item, "itemId")?;
        let body = &item["body"];
        let mut summary = None;
        let mut row = AgentMessage {
            id: key.clone(),
            ts_unix: item["observedAt"].as_u64().unwrap_or(0) / 1000,
            role: "system".into(),
            kind: "text".into(),
            ..Default::default()
        };
        match body["kind"].as_str() {
            Some("message") => {
                let role = body["role"].as_str().unwrap_or("system");
                row.role = match role {
                    "user" | "assistant" | "tool" | "system" => role,
                    "reasoning" => "assistant",
                    _ => "system",
                }
                .into();
                if role == "reasoning" {
                    row.phase = "reasoning".into();
                }
                for (index, block) in body["blocks"]
                    .as_array()
                    .ok_or_else(invalid)?
                    .iter()
                    .enumerate()
                {
                    let mut part = row.clone();
                    part.id = format!("{}:{index}", hex::encode(&key));
                    match block["type"].as_str() {
                        Some("text") => {
                            let text = block["text"].as_str().unwrap_or_default();
                            // An answer to async questions reads as its answers.
                            part.text = (role == "user")
                                .then(|| crate::questions::reply_text(text))
                                .flatten()
                                .unwrap_or_else(|| text.into());
                        }
                        Some("tool-call") => {
                            part.kind = "tool_call".into();
                            part.tool_name = block["name"].as_str().unwrap_or("tool").into();
                            part.tool_call_id = block["id"].as_str().unwrap_or(&key).into();
                            part.text = input_text(&block["input"]);
                        }
                        Some("tool-result") => {
                            part.kind = "tool_result".into();
                            part.role = "tool".into();
                            part.tool_call_id = block["toolUseId"].as_str().unwrap_or(&key).into();
                            part.text = block["text"].as_str().unwrap_or("Tool result").into();
                            part.tool_status = tool_status(&block["state"]).into();
                        }
                        Some("image-ref") => {
                            use base64::{Engine, engine::general_purpose::STANDARD};
                            if let Some(bytes) = block["previewJpeg"]
                                .as_str()
                                .filter(|s| s.len() <= 24 * 1024)
                                .and_then(|s| STANDARD.decode(s).ok())
                            {
                                part.preview_jpegs.push(bytes);
                                part.image_sha256.push(
                                    block["originalSha256"]
                                        .as_str()
                                        .filter(|s| s.len() == 44)
                                        .and_then(|s| STANDARD.decode(s).ok())
                                        .filter(|v| v.len() == 32)
                                        .unwrap_or_default(),
                                );
                            }
                            part.text = format!(
                                "[{}]",
                                block["alt"]
                                    .as_str()
                                    .unwrap_or(crate::inline_image::UNAVAILABLE)
                            )
                        }
                        _ => part.text = "[Additional session content not rendered]".into(),
                    }
                    if !part.text.is_empty() || part.kind == "tool_result" {
                        messages.push(part);
                    }
                }
                continue;
            }
            Some("tool-call") => {
                row.role = "assistant".into();
                row.kind = "tool_call".into();
                row.tool_name = body["name"].as_str().unwrap_or("tool").into();
                row.tool_call_id = body["callId"].as_str().unwrap_or(&key).into();
                row.text = input_text(&body["input"]);
                row.tool_status = tool_status(&body["state"]).into();
                messages.push(row.clone());
                if body["output"].is_object()
                    && (!body["output"]["head"]
                        .as_str()
                        .unwrap_or_default()
                        .is_empty()
                        || matches!(
                            row.tool_status.as_str(),
                            "completed" | "failed" | "interrupted"
                        ))
                {
                    row.id = format!("{key}:output");
                    row.kind = "tool_result".into();
                    row.role = "tool".into();
                    row.text = bounded(&body["output"]);
                    messages.push(row);
                }
                continue;
            }
            Some("diff") => {
                row.kind = "tool_result".into();
                row.tool_name = "diff".into();
                // The patch already carries file headers. A display label before
                // `diff --git` would become a spurious zero-change file card.
                row.text = bounded(&body["patch"]);
                if row.text.is_empty() {
                    row.text = body["path"].as_str().unwrap_or_default().into();
                }
            }
            // Async questions the next message answered or passed by: the
            // agent's message already says what it asked.
            Some("question")
                if body["async"] == true
                    && (body["resolution"]["state"] != "open"
                        || last_sent.is_some_and(|sent| sent > position)) =>
            {
                continue;
            }
            Some("approval" | "question") => {
                row.text = [
                    "title",
                    "description",
                    "detail",
                    "question",
                    "decisionReason",
                    "blockedPath",
                ]
                .iter()
                .filter_map(|k| body[k].as_str())
                .collect::<Vec<_>>()
                .join("\n");
                if body["subject"]["kind"] == "plan" {
                    row.text.push_str(&format!(
                        "\n{}",
                        body["subject"]["text"].as_str().unwrap_or_default()
                    ));
                }
                // Only the exact offered approval labels are actionable. Unknown
                // subject kinds and structured question forms remain visibly unavailable.
                if body["kind"] == "approval"
                    && body["resolution"]["state"] == "pending"
                    && (body["subject"].is_null() || body["subject"]["kind"] == "plan")
                {
                    let options = body["options"]
                        .as_array()
                        .ok_or_else(invalid)?
                        .iter()
                        .map(|o| string(o, "label"))
                        .collect::<Result<Vec<_>, _>>()?;
                    let unique = options
                        .iter()
                        .collect::<std::collections::HashSet<_>>()
                        .len()
                        == options.len();
                    if unique && !options.is_empty() {
                        pending.push(PendingInteraction {
                            id: interaction_id(item),
                            session: session.into(),
                            kind: "approval".into(),
                            prompt: row.text.clone(),
                            options,
                            ..Default::default()
                        });
                    }
                } else if body["kind"] == "question"
                    && (body["resolution"]["state"] == "pending" || body["async"] == true)
                    && body["questions"].is_array()
                {
                    let questions = body["questions"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|q| {
                            Ok(muster_proto::v1::InteractionQuestion {
                                id: string(q, "id")?,
                                header: q["header"].as_str().unwrap_or_default().into(),
                                prompt: string(q, "question")?,
                                multi_select: q["multiSelect"] == true,
                                allow_text: q["freeTextQuestionId"].is_string(),
                                header_text: None,
                                options: q["options"]
                                    .as_array()
                                    .ok_or_else(invalid)?
                                    .iter()
                                    .map(|o| {
                                        Ok(muster_proto::v1::QuestionOption {
                                            id: string(o, "id")?,
                                            label: string(o, "label")?,
                                            description: o["description"]
                                                .as_str()
                                                .unwrap_or_default()
                                                .into(),
                                            description_text: None,
                                        })
                                    })
                                    .collect::<Result<Vec<_>, Error>>()?,
                            })
                        })
                        .collect::<Result<Vec<_>, Error>>()?;
                    pending.push(PendingInteraction {
                        id: interaction_id(item),
                        session: session.into(),
                        kind: "question".into(),
                        prompt: row.text.clone(),
                        questions,
                        ..Default::default()
                    });
                } else if body["resolution"]["state"] == "pending" {
                    row.text.push_str(
                        "\nThis prompt shape is unsupported. Interrupt the turn to continue.",
                    );
                }
            }
            Some("status") => {
                row.text = body["text"].as_str().unwrap_or_default().into();
                // A notice its turn ended, such as a retry that recovered.
                if row.text.is_empty() {
                    continue;
                }
            }
            // A Codex turn's plan, as Claude Desktop's plan card shows one.
            Some("plan") => {
                row.role = "assistant".into();
                row.kind = "provider_card".into();
                row.tool_name = crate::claude_cards::PLAN.into();
                row.text = plan_text(&body["steps"]);
                if row.text.is_empty() {
                    continue;
                }
            }
            Some("turn") => {
                row.kind = "turn_status".into();
                row.text = format!("Turn: {}", body["state"].as_str().unwrap_or("unknown"));
                if let Some(detail) = diagnostic::error_text(&body["error"]) {
                    row.text.push('\n');
                    row.text.push_str(&detail);
                }
                summary = turn_summary(&key, &body["usage"], row.ts_unix);
            }
            // Per-request usage is folded into its turn boundary (ADR 0010).
            Some("usage") => continue,
            _ => row.text = "[Unsupported CLI journal item]".into(),
        }
        if let Some(agent) = body["agentId"].as_str().or(item["agentId"].as_str()) {
            row.text = format!("[Subagent {agent}]\n{}", row.text);
        }
        messages.push(row);
        messages.extend(summary);
    }
    Ok((messages, pending))
}
/// The turn a send opened and no `turn:` boundary has closed (ADR 0010):
/// when the send was journaled and the output tokens its responses reported
/// so far. Codex sums the turn's `usage:<turn>` item; Claude's responses wait
/// in the pending item until the turn's `result`, which clears it.
pub(super) fn progress(items: &[Value]) -> Option<muster_proto::v1::TurnProgress> {
    use super::runtime::CLAUDE_PENDING;
    let id = |item: &Value| item["itemId"].as_str().unwrap_or_default().to_owned();
    let start = items
        .iter()
        .rposition(|i| id(i).starts_with("turn:") || id(i).starts_with("user:"))?;
    if !id(&items[start]).starts_with("user:") {
        return None;
    }
    let mut output = None;
    for item in &items[start..] {
        let body = &item["body"];
        if body["kind"] == "usage" && id(item) != CLAUDE_PENDING && id(item).starts_with("usage:") {
            *output.get_or_insert(0) += body["output"].as_u64().unwrap_or(0);
        }
    }
    if let Some(pending) = items
        .iter()
        .find(|i| id(i) == CLAUDE_PENDING)
        .and_then(|i| i["body"]["pending"].as_object())
        .filter(|p| !p.is_empty())
    {
        for request in pending.values() {
            *output.get_or_insert(0) += request["counts"][1].as_u64().unwrap_or(0);
        }
    }
    Some(muster_proto::v1::TurnProgress {
        started_unix: items[start]["observedAt"].as_u64().unwrap_or(0) / 1000,
        output_tokens: output.unwrap_or(0),
        tokens_known: output.is_some(),
    })
}
/// The usage footer of a finished CLI turn. Its cost is the sum of the
/// requests' own estimates, as transcript turns are priced (ADR 0010).
fn turn_summary(key: &str, usage: &Value, ts_unix: u64) -> Option<AgentMessage> {
    let count = |field: &str| usage[field].as_u64();
    let counts = [
        count("input")?,
        count("output")?,
        count("cacheRead").unwrap_or(0),
        count("cacheWrite").unwrap_or(0),
    ];
    Some(AgentMessage {
        id: format!("{key}:usage"),
        ts_unix,
        role: "system".into(),
        kind: "turn_summary".into(),
        usage: Some(crate::usage::cli_turn(
            usage["model"].as_str().unwrap_or_default(),
            counts,
            count("requests").unwrap_or(1),
            usage["cost"].as_f64(),
        )),
        ..Default::default()
    })
}
/// A tool call's input as a row shows it: a string as it is, anything
/// else as JSON.
fn input_text(input: &Value) -> String {
    input
        .as_str()
        .map_or_else(|| input.to_string(), str::to_owned)
}
/// Plan steps as a plan card lists them: `- ✓ done`, `- ◉ doing`,
/// `- ○ to do`.
fn plan_text(steps: &Value) -> String {
    let escape = |s: &str| {
        s.replace('\\', "\\\\")
            .replace('[', "\\[")
            .replace(']', "\\]")
            .replace('*', "\\*")
            .replace('`', "\\`")
            .replace('<', "&lt;")
    };
    steps
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|step| {
            let text = step["step"].as_str()?.trim();
            (!text.is_empty()).then(|| {
                let mark = match step["status"].as_str() {
                    Some("completed") => "✓",
                    Some("inProgress" | "in_progress") => "◉",
                    _ => "○",
                };
                format!("- {mark} {}", escape(text))
            })
        })
        .collect::<Vec<_>>()
        .join("\n")
}
fn bounded(value: &Value) -> String {
    let mut text = value["head"].as_str().unwrap_or_default().to_string();
    if value["truncated"] == true {
        text.push_str("\n[Output truncated]");
    }
    text
}

// A transcript label is evidence, not a success inference from receiving output.
fn tool_status(value: &Value) -> &'static str {
    match value.as_str() {
        Some("running" | "inProgress") => "running",
        Some("completed") => "completed",
        Some("failed" | "declined") => "failed",
        Some("interrupted" | "cancelled") => "interrupted",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn failed_turn_displays_provider_message() {
        let item = json!({"itemId":"end","body":{"kind":"turn","state":"failed","error":{"message":"Please upgrade Codex."}}});
        let (messages, _) = project("s", &[item]).unwrap();
        assert_eq!(messages[0].kind, "turn_status");
        assert_eq!(messages[0].text, "Turn: failed\nPlease upgrade Codex.");
    }
    #[test]
    fn a_running_turn_reports_its_send_time_and_output_so_far() {
        let finished = vec![
            json!({"itemId":"user:a","observedAt":1_000,"body":{"kind":"message","role":"user","blocks":[]}}),
            json!({"itemId":"usage:t1","observedAt":2_000,"body":{"kind":"usage","output":50}}),
            json!({"itemId":"turn:t1","observedAt":3_000,"body":{"kind":"turn","state":"completed"}}),
        ];
        assert!(
            progress(&finished).is_none(),
            "a closed turn is not running"
        );
        // Codex: the new turn's usage item, not the previous turn's.
        let mut codex = finished.clone();
        codex.push(json!({"itemId":"user:b","observedAt":60_000,"body":{"kind":"message","role":"user","blocks":[]}}));
        let waiting = progress(&codex).unwrap();
        assert_eq!(waiting.started_unix, 60);
        assert!(!waiting.tokens_known, "no response has reported usage yet");
        codex.push(
            json!({"itemId":"usage:t2","observedAt":61_000,"body":{"kind":"usage","output":1234}}),
        );
        let running = progress(&codex).unwrap();
        assert!(running.tokens_known);
        assert_eq!(running.output_tokens, 1234);
        // Claude: the pending item, wherever the journal first placed it.
        let claude = vec![
            json!({"itemId":"usage:claude-pending","observedAt":62_000,"body":{"kind":"usage","pending":{
                "m1":{"counts":[100,40,0,0,0]},"m2":{"counts":[100,2,0,0,0]}}}}),
            json!({"itemId":"user:c","observedAt":61_000,"body":{"kind":"message","role":"user","blocks":[]}}),
        ];
        let running = progress(&claude).unwrap();
        assert_eq!((running.started_unix, running.output_tokens), (61, 42));
    }
    #[test]
    fn a_finished_turn_carries_its_usage_footer() {
        let items = vec![
            json!({"itemId":"usage:t1","body":{"kind":"usage","input":1000,"output":50,"cacheRead":800,"cacheWrite":0,"requests":2}}),
            json!({"itemId":"turn:t1","observedAt":5000,"body":{"kind":"turn","state":"completed","usage":{"model":"gpt-5.5","input":1000,"output":50,"cacheRead":800,"cacheWrite":0,"requests":2,"cost":0.25}}}),
            json!({"itemId":"turn:t2","body":{"kind":"turn","state":"completed","usage":{"model":"gpt-5.5","input":10,"output":1,"requests":1,"cost":null}}}),
        ];
        let (messages, _) = project("s", &items).unwrap();
        assert_eq!(messages.len(), 4);
        assert_eq!(messages[0].kind, "turn_status");
        // The stored per-request cost sum is shown, not re-estimated from totals.
        let unpriced = messages[3].usage.as_ref().unwrap();
        assert!(!unpriced.cost_known && unpriced.cost_source == "unavailable");
        let summary = &messages[1];
        assert_eq!(
            (summary.id.as_str(), summary.kind.as_str()),
            ("turn:t1:usage", "turn_summary")
        );
        assert_eq!(summary.ts_unix, 5);
        let usage = summary.usage.as_ref().unwrap();
        assert_eq!(
            (
                usage.input_tokens,
                usage.output_tokens,
                usage.cache_read_tokens,
                usage.request_count
            ),
            (1000, 50, 800, 2)
        );
        assert!(usage.tokens_known && usage.cache_hit_known);
        assert!(usage.cost_known && usage.cost_usd == 0.25 && usage.cost_source == "estimated");
        assert_eq!(usage.cache_hit_percent, 80.0);
        assert!(!usage.first_request_cache_hit_known);
        // A turn without usage keeps the single boundary row.
        let plain = json!({"itemId":"turn:t2","body":{"kind":"turn","state":"completed"}});
        assert_eq!(project("s", &[plain]).unwrap().0.len(), 1);
    }
    #[test]
    fn diff_preserves_patch_without_a_synthetic_file_prelude() {
        let patch = "diff --git a/readme.txt b/readme.txt\n--- a/readme.txt\n+++ b/readme.txt\n@@ -1 +1 @@\n-before\n+after\n";
        let item = json!({"itemId":"diff","body":{"kind":"diff","path":"Turn changes","patch":{"head":patch}}});
        let (messages, _) = project("s", &[item]).unwrap();
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].tool_name, "diff");
        assert_eq!(messages[0].text, patch);
    }

    #[test]
    fn reasoning_and_turn_boundaries_are_not_plain_prose() {
        let items = vec![
            json!({"itemId":"think","body":{"kind":"message","role":"reasoning","blocks":[{"type":"text","text":"Checking"}]}}),
            json!({"itemId":"end","body":{"kind":"turn","state":"interrupted"}}),
        ];
        let (messages, _) = project("s", &items).unwrap();
        assert_eq!(messages[0].phase, "reasoning");
        assert_eq!(messages[1].kind, "turn_status");
        assert_eq!(messages[1].text, "Turn: interrupted");
    }
    #[test]
    fn tool_receipt_and_status_remain_independent() {
        let item = |state: &str, output: &str| json!({"itemId":"call","body":{"kind":"tool-call","callId":"c","name":"shell","input":"pwd","state":state,"output":{"head":output}}});
        let (running, _) = project("s", &[item("inProgress", "")]).unwrap();
        assert_eq!(running.len(), 1);
        assert_eq!(running[0].tool_status, "running");
        let (partial, _) = project("s", &[item("inProgress", "partial")]).unwrap();
        assert_eq!(partial.len(), 2);
        assert_eq!(partial[1].tool_status, "running");
        let (failed, _) = project("s", &[item("failed", "")]).unwrap();
        assert_eq!(failed.len(), 2);
        assert_eq!(failed[1].tool_status, "failed");
        let (unknown, _) = project("s", &[item("futureState", "output")]).unwrap();
        assert!(unknown[1].tool_status.is_empty());
    }
}
