//! Native provider frames -> revisioned CLI journal, wholly in Rust.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
pub(super) fn event(rt: &NativeRuntime, s: &Session, f: &Value) -> Result<(), Error> {
    if s.agent == "codex" {
        codex(rt, s, f)
    } else {
        claude(rt, s, f)
    }
}
fn message(role: &str, text: &str) -> Value {
    json!({"kind":"message","role":role,"blocks":[{"type":"text","text":text}]})
}
fn image_block(preview: Option<Vec<u8>>) -> Value {
    json!({"type":"image-ref","alt":if preview.is_some() {"Image"} else {crate::inline_image::UNAVAILABLE},
        "previewJpeg":preview.map(|jpeg| STANDARD.encode(jpeg))})
}
fn codex(rt: &NativeRuntime, s: &Session, f: &Value) -> Result<(), Error> {
    let method = f["method"].as_str().unwrap_or_default();
    let p = &f["params"];
    // A child's subagent notifications must not change its root turn or prompts.
    if p.get("threadId").is_some() && p["threadId"] != s.provider_id {
        return Ok(());
    }
    if f.get("id").is_some() && !method.is_empty() {
        let key = format!(
            "prompt:{}:{}",
            s.generation,
            hex::encode(f["id"].to_string())
        );
        let mut body = json!({"resolution":{"state":"pending","selectedOptionId":null},"generation":s.generation,"request":f["id"],"method":method});
        match method {
            "item/commandExecution/requestApproval" | "item/fileChange/requestApproval" => {
                body["kind"] = json!("approval");
                body["title"] = json!(if method.contains("commandExecution") {
                    "Run command"
                } else {
                    "Apply file changes"
                });
                // Preserve every scope-bearing field, including network/extra permissions.
                body["detail"] = json!(serde_json::to_string_pretty(p).unwrap_or_default());
                let offered = p["availableDecisions"].as_array();
                let options: Vec<_> = [
                    ("accept", "Allow once"),
                    ("decline", "Deny"),
                    ("cancel", "Cancel turn"),
                ]
                .into_iter()
                .filter(|(v, _)| offered.is_none_or(|o| o.contains(&json!(v))))
                .map(|(id, label)| json!({"id":id,"label":label}))
                .collect();
                body["options"] = json!(options);
            }
            "item/tool/requestUserInput" => {
                body["kind"] = json!("question");
                body["question"] = json!("Agent questions");
                let mut questions = Vec::new();
                for q in p["questions"]
                    .as_array()
                    .ok_or_else(|| unavailable("Invalid CLI question"))?
                {
                    let options: Vec<_> = q["options"].as_array().into_iter().flatten().enumerate().map(|(i,o)| json!({"id":i.to_string(),"label":o["label"],"description":o["description"]})).collect();
                    questions.push(json!({"id":q["id"],"question":q["question"],"header":q["header"],"multiSelect":false,"options":options,"freeTextQuestionId":if q["isOther"]==true{q["id"].clone()}else{Value::Null}}));
                }
                body["questions"] = json!(questions);
            }
            _ => {
                body["kind"] = json!("status");
                body["text"] = json!(format!(
                    "Unsupported CLI request: {method}. Interrupt this turn to continue."
                ));
                body["resolution"] = Value::Null;
            }
        }
        return rt.item(&s.id, &key, body);
    }
    match method {
        "turn/started" => rt.update(&s.id, |s| { s.turn = p["turn"]["id"].as_str().unwrap_or_default().into(); s.state = "running".into(); s.clear_suggestion(); }),
        "turn/completed" => {
            rt.update(&s.id, |s| { s.state = match p["turn"]["status"].as_str() { Some("completed")=>"completed", Some("interrupted")=>"interrupted", _=>"unverifiable" }.into(); s.turn.clear(); })?;
            rt.cancel_prompts(&s.id)?;
            let turn = p["turn"]["id"].as_str().unwrap_or("unknown");
            let mut body = json!({"kind":"turn","state":p["turn"]["status"],"error":p["turn"]["error"]});
            // The turn's usage travels with its boundary (ADR 0375).
            if let Some(usage) = rt.item_body(&s.id, &format!("usage:{turn}"))? {
                body["usage"] = usage;
            }
            rt.item(&s.id,&format!("turn:{turn}"),body)?;
            // The next prompt the composer suggests (ADR 0413).
            if p["turn"]["status"] == "completed" {
                rt.want_sample(&s.id, p["turn"]["id"].as_str().unwrap_or_default());
            }
            Ok(())
        }
        "thread/tokenUsage/updated" => codex_usage(rt, s, p),
        "serverRequest/resolved" => {
            let key = format!("prompt:{}:{}",s.generation,hex::encode(p["requestId"].to_string()));
            if let Some(item)=rt.items(&s.id)?.iter().find(|i|i["itemId"]==key) { let mut body=item["body"].clone(); if body["resolution"]["state"]=="pending" { body["resolution"]["state"]=json!("cancelled");rt.item(&s.id,&key,body)?; } } Ok(())
        }
        "item/started" | "item/completed" => {
            let item=&p["item"];let key=format!("{}:{}",p["turnId"].as_str().unwrap_or(&s.turn),item["id"].as_str().unwrap_or("item"));
            let body=match item["type"].as_str() {
                Some("userMessage") => {
                    // The send receipt already records the user's text.
                    let blocks: Vec<_> = item["content"].as_array().into_iter().flatten()
                        .filter(|b| matches!(b["type"].as_str(), Some("localImage" | "image")))
                        .take(crate::inline_image::MAX_PREVIEWS)
                        .map(|b| image_block(crate::inline_image::codex(b, Some(Path::new(&s.cwd)))))
                        .collect();
                    if blocks.is_empty() { return Ok(()); }
                    json!({"kind":"message","role":"user","blocks":blocks})
                }
                Some("imageView") => json!({"kind":"message","role":"system","blocks":[image_block(crate::inline_image::codex(item, Some(Path::new(&s.cwd))))]}),
                Some("functionCallOutput" | "sleep" | "subAgentActivity" | "hookPrompt") => {
                    let Some(m) = crate::codex_history::project(&key, item, 0, None) else {return Ok(());};
                    if m.kind == crate::model::MessageKind::ToolResult {
                        json!({"kind":"message","role":"tool","blocks":[{"type":"tool-result","text":m.text,"toolUseId":item["id"]}]})
                    } else { message(m.role.as_str(), &m.text) }
                }
                Some("agentMessage"|"plan")=>message("assistant",item["text"].as_str().unwrap_or_default()),
                Some("reasoning")=>message("reasoning",&item["summary"].as_array().map(|a|a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n")).unwrap_or_default()),
                Some("commandExecution")=>json!({"kind":"tool-call","name":"shell","callId":key,"input":item["command"],"state":if item["exitCode"].as_i64().is_some_and(|code| code != 0) { json!("failed") } else { item["status"].clone() },"output":{"head":item["aggregatedOutput"].as_str().unwrap_or_default(),"truncated":false}}),
                Some("fileChange")=>json!({"kind":"tool-call","name":"file changes","callId":key,"input":item["changes"],"state":item["status"]}),
                Some("mcpToolCall"|"dynamicToolCall"|"collabToolCall")=>json!({"kind":"tool-call","name":item["tool"],"callId":key,"input":item["arguments"],"state":item["status"],"output":{"head":item["result"].to_string(),"truncated":false}}),
                _=>json!({"kind":"status","text":format!("{}: {}",item["type"].as_str().unwrap_or("CLI activity"),item)})
            };rt.item(&s.id,&key,body)
        }
        "item/agentMessage/delta" | "item/plan/delta" | "item/reasoning/summaryTextDelta" => {
            let key=format!("{}:{}",p["turnId"].as_str().unwrap_or(&s.turn),p["itemId"].as_str().unwrap_or("message"));
            let mut body=rt.item_body(&s.id,&key)?.unwrap_or_else(||message(if method.contains("reasoning"){"reasoning"}else{"assistant"},""));
            let text=format!("{}{}",body["blocks"][0]["text"].as_str().unwrap_or_default(),p["delta"].as_str().unwrap_or_default());body["blocks"][0]["text"]=json!(text);rt.item(&s.id,&key,body)
        }
        "turn/diff/updated"=>rt.item(&s.id,&format!("diff:{}",p["turnId"].as_str().unwrap_or(&s.turn)),json!({"kind":"diff","path":"Turn changes","patch":{"head":p["diff"],"truncated":false}})),
        "error"=>rt.item(&s.id,&format!("error:{}",random()),json!({"kind":"status","text":diagnostic::error_text(&p["error"]).unwrap_or_else(||"CLI agent reported an error; inspect its sign-in, limits and configuration.".into())})),
        _=>Ok(())
    }
}
/// A turn's usage as the journal keeps it (ADR 0375): token sums, the request
/// count and the sum of per-request cost estimates (null once a request had
/// no price).
fn usage_body(provider: &str) -> Value {
    json!({"kind":"usage","provider":provider,"model":"","input":0,"output":0,
        "cacheRead":0,"cacheWrite":0,"requests":0,"cost":0.0})
}
/// Add one request, `[input including cache, output, cache read, cache
/// write, of which 1-hour writes]`, priced on its own.
fn add_request(body: &mut Value, model: &str, tier: &str, counts: [u64; 5]) {
    let [input, output, read, write, hour] = counts;
    let cost = crate::usage::request_cost(model, tier, [input, output, read, write], hour);
    for (field, n) in [
        ("input", input),
        ("output", output),
        ("cacheRead", read),
        ("cacheWrite", write),
        ("requests", 1),
    ] {
        body[field] = json!(body[field].as_u64().unwrap_or(0) + n);
    }
    body["cost"] = match (body["cost"].as_f64(), cost) {
        (Some(sum), Some(cost)) => json!(sum + cost),
        _ => Value::Null,
    };
    if body["model"].as_str().is_none_or(str::is_empty) {
        body["model"] = json!(model);
    }
}
/// Add Codex's per-request `last` usage to the turn's usage item. Codex
/// repeats the thread's current totals, with the previous request as `last`,
/// when rate limits update at the start of a response; a cumulative total
/// already seen in this session is never a new request, whichever turn the
/// repeat names.
fn codex_usage(rt: &NativeRuntime, s: &Session, p: &Value) -> Result<(), Error> {
    let turn = p["turnId"].as_str().unwrap_or(&s.turn);
    let last = &p["tokenUsage"]["last"];
    let Some(total) = p["tokenUsage"]["total"]["totalTokens"].as_u64() else {
        return Ok(());
    };
    if turn.is_empty() || !last.is_object() || s.usage_total == Some(total) {
        return Ok(());
    }
    rt.update(&s.id, |s| s.usage_total = Some(total))?;
    // A composer sample between turns is Muster's request, not the user's
    // turn (ADR 0413): its total is noted, never added.
    if s.sampling && s.turn.is_empty() {
        return Ok(());
    }
    let count = |field: &str| last[field].as_u64().unwrap_or(0);
    let key = format!("usage:{turn}");
    let mut body = rt
        .item_body(&s.id, &key)?
        .unwrap_or_else(|| usage_body("codex"));
    add_request(
        &mut body,
        &s.usage_model,
        &s.usage_tier,
        [
            count("inputTokens"),
            count("outputTokens"),
            count("cachedInputTokens"),
            count("cacheWriteInputTokens"),
            0,
        ],
    );
    rt.item(&s.id, &key, body)
}
/// Claude's message usage awaiting its turn's `result`, keyed by message id.
pub(in crate::cli) const CLAUDE_PENDING: &str = "usage:claude-pending";
/// `[input including cache, output, cache read, cache write, 1-hour writes]`
/// of one Claude API response. Claude's `input_tokens` excludes cache reads
/// and writes; the shared accounting counts them as input.
fn claude_counts(usage: &Value) -> [u64; 5] {
    let count = |field: &str| usage[field].as_u64().unwrap_or(0);
    let (read, write) = (
        count("cache_read_input_tokens"),
        count("cache_creation_input_tokens"),
    );
    let hour = usage["cache_creation"]["ephemeral_1h_input_tokens"]
        .as_u64()
        .unwrap_or(0)
        .min(write);
    [
        count("input_tokens") + read + write,
        count("output_tokens"),
        read,
        write,
        hour,
    ]
}
fn claude_tier(usage: &Value) -> &str {
    usage["speed"]
        .as_str()
        .or(usage["service_tier"].as_str())
        .unwrap_or_default()
}
/// Record one Claude response's usage. Streaming repeats a message with
/// growing output, so each count keeps its largest value.
fn claude_message_usage(
    rt: &NativeRuntime,
    s: &Session,
    id: &str,
    model: &str,
    usage: &Value,
) -> Result<(), Error> {
    if id.is_empty() || !usage.is_object() {
        return Ok(());
    }
    let mut body = rt
        .item_body(&s.id, CLAUDE_PENDING)?
        .filter(|b| b["pending"].is_object())
        .unwrap_or_else(|| json!({"kind":"usage","pending":{}}));
    let entry = &mut body["pending"][id];
    let previous: Vec<u64> = entry["counts"]
        .as_array()
        .map(|c| c.iter().map(|n| n.as_u64().unwrap_or(0)).collect())
        .unwrap_or_default();
    let counts: Vec<u64> = claude_counts(usage)
        .iter()
        .enumerate()
        .map(|(i, n)| (*n).max(previous.get(i).copied().unwrap_or(0)))
        .collect();
    if counts == previous {
        return Ok(());
    }
    entry["counts"] = json!(counts);
    if !model.is_empty() {
        entry["model"] = json!(model);
    }
    let tier = claude_tier(usage);
    if !tier.is_empty() {
        entry["tier"] = json!(tier);
    }
    rt.item(&s.id, CLAUDE_PENDING, body)
}
/// The usage of the turn a Claude `result` ends: its responses priced one by
/// one, or, from a CLI that reported none, the result's totals where they
/// price exactly.
fn claude_turn_usage(rt: &NativeRuntime, s: &Session, f: &Value) -> Result<Option<Value>, Error> {
    let mut body = usage_body("claude");
    if let Some(pending) = rt.item_body(&s.id, CLAUDE_PENDING)?
        && let Some(requests) = pending["pending"].as_object()
        && !requests.is_empty()
    {
        for request in requests.values() {
            let mut counts = [0; 5];
            for (slot, n) in counts
                .iter_mut()
                .zip(request["counts"].as_array().into_iter().flatten())
            {
                *slot = n.as_u64().unwrap_or(0);
            }
            let model = request["model"].as_str().unwrap_or(&s.usage_model);
            add_request(
                &mut body,
                model,
                request["tier"].as_str().unwrap_or_default(),
                counts,
            );
        }
        rt.item(&s.id, CLAUDE_PENDING, json!({"kind":"usage","pending":{}}))?;
        return Ok(Some(body));
    }
    let usage = &f["usage"];
    if !usage.is_object() {
        return Ok(None);
    }
    let model = f["modelUsage"]
        .as_object()
        .filter(|models| models.len() == 1)
        .and_then(|models| models.keys().next().cloned())
        .unwrap_or_else(|| s.usage_model.clone());
    let requests = f["num_turns"].as_u64().unwrap_or(1).max(1);
    let counts = claude_counts(usage);
    add_request(&mut body, &model, claude_tier(usage), counts);
    body["requests"] = json!(requests);
    if requests > 1 && crate::usage::reaches_context_tier(&model, counts[0]) {
        // The totals may cross a context tier no single response reached.
        body["cost"] = Value::Null;
    }
    Ok(Some(body))
}
fn claude(rt: &NativeRuntime, s: &Session, f: &Value) -> Result<(), Error> {
    match f["type"].as_str() {
        Some("stream_event") => {
            let event = &f["event"];
            match event["type"].as_str() {
                Some("message_start") => {
                    let message = &event["message"];
                    let message_id = string(message, "id")?;
                    claude_message_usage(
                        rt,
                        s,
                        &message_id,
                        message["model"].as_str().unwrap_or_default(),
                        &message["usage"],
                    )?;
                    rt.update(&s.id, |s| s.stream_message = message_id)
                }
                Some("message_delta") => {
                    claude_message_usage(rt, s, &s.stream_message, "", &event["usage"])
                }
                Some("content_block_start") if !s.stream_message.is_empty() => {
                    let key = format!(
                        "{}:{}",
                        s.stream_message,
                        event["index"].as_u64().unwrap_or(0)
                    );
                    let block = &event["content_block"];
                    let body = match block["type"].as_str() {
                        Some("text") => {
                            message("assistant", block["text"].as_str().unwrap_or_default())
                        }
                        Some("thinking") => {
                            message("reasoning", block["thinking"].as_str().unwrap_or_default())
                        }
                        Some("tool_use") => {
                            json!({"kind":"tool-call","name":block["name"],"callId":block["id"],"input":block["input"],"state":"running"})
                        }
                        _ => return Ok(()),
                    };
                    rt.item(&s.id, &key, body)
                }
                Some("content_block_delta") if !s.stream_message.is_empty() => {
                    let key = format!(
                        "{}:{}",
                        s.stream_message,
                        event["index"].as_u64().unwrap_or(0)
                    );
                    let Some(mut body) = rt.item_body(&s.id, &key)? else {
                        return Ok(());
                    };
                    let delta = &event["delta"];
                    match delta["type"].as_str() {
                        Some("text_delta" | "thinking_delta") => {
                            let text = delta["text"]
                                .as_str()
                                .or(delta["thinking"].as_str())
                                .unwrap_or_default();
                            body["blocks"][0]["text"] = json!(format!(
                                "{}{}",
                                body["blocks"][0]["text"].as_str().unwrap_or_default(),
                                text
                            ));
                        }
                        Some("input_json_delta") => {
                            let partial = format!(
                                "{}{}",
                                body["partial"].as_str().unwrap_or_default(),
                                delta["partial_json"].as_str().unwrap_or_default()
                            );
                            body["input"] =
                                serde_json::from_str(&partial).unwrap_or(json!(partial));
                            body["partial"] = json!(partial);
                        }
                        _ => return Ok(()),
                    }
                    rt.item(&s.id, &key, body)
                }
                _ => Ok(()),
            }
        }
        Some("system") if f["subtype"] == "init" => {
            let id = string(f, "session_id")?;
            if !s.provider_id.is_empty() && id != s.provider_id {
                return Err(Error::Conflict("Claude resumed a different session".into()));
            }
            let model = f["model"].as_str().unwrap_or_default().to_owned();
            // A new process: usage of a turn that never reached its result
            // must not be charged to the next one.
            rt.item(&s.id, CLAUDE_PENDING, json!({"kind":"usage","pending":{}}))?;
            rt.update(&s.id, |s| {
                s.provider_id = id;
                if !model.is_empty() {
                    s.usage_model = model;
                }
            })
        }
        Some("assistant" | "user") => {
            if f["type"] == "assistant" {
                let message = &f["message"];
                claude_message_usage(
                    rt,
                    s,
                    message["id"].as_str().unwrap_or_default(),
                    message["model"].as_str().unwrap_or_default(),
                    &message["usage"],
                )?;
            }
            let key = f["message"]["id"]
                .as_str()
                .or(f["uuid"].as_str())
                .unwrap_or("message");
            for (index, block) in f["message"]["content"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                let key = format!("{key}:{index}");
                let body = match block["type"].as_str() {
                    Some("image") => {
                        json!({"kind":"message","role":f["type"],"blocks":[image_block(crate::inline_image::claude(block))]})
                    }
                    Some("fallback") => message("system", &crate::claude_cards::fallback(block)),
                    Some("text") if f["type"] == "assistant" => {
                        message("assistant", block["text"].as_str().unwrap_or_default())
                    }
                    Some("thinking") => {
                        message("reasoning", block["thinking"].as_str().unwrap_or_default())
                    }
                    Some("tool_use") => {
                        json!({"kind":"tool-call","name":block["name"],"callId":block["id"],"input":block["input"],"state":"running"})
                    }
                    Some("tool_result") => {
                        let mut blocks = Vec::new();
                        if let Some(parts) = block["content"].as_array() {
                            for part in parts {
                                match part["type"].as_str() {
                                    Some("image") => blocks.push(image_block(crate::inline_image::claude(part))),
                                    Some("text") => blocks.push(json!({"type":"tool-result","toolUseId":block["tool_use_id"],"state":if block["is_error"]==true{"failed"}else{"completed"},"text":part["text"]})),
                                    _ => {}
                                }
                            }
                        } else {
                            blocks.push(json!({"type":"tool-result","toolUseId":block["tool_use_id"],"state":if block["is_error"]==true{"failed"}else{"completed"},"text":block["content"]}));
                        }
                        json!({"kind":"message","role":"tool","blocks":blocks})
                    }
                    _ => continue,
                };
                rt.item(&s.id, &key, body)?;
            }
            Ok(())
        }
        Some("result") => {
            rt.update(&s.id, |s| {
                s.state = if f["is_error"] == true {
                    "unverifiable"
                } else {
                    "completed"
                }
                .into();
                s.turn.clear();
            })?;
            rt.cancel_prompts(&s.id)?;
            let mut body =
                json!({"kind":"turn","state":if f["is_error"]==true{"failed"}else{"completed"}});
            if let Some(usage) = claude_turn_usage(rt, s, f)? {
                body["usage"] = usage;
            }
            rt.item(
                &s.id,
                &format!("turn:{}", f["uuid"].as_str().unwrap_or(&random())),
                body,
            )
        }
        Some("control_request") => {
            let request = &f["request"];
            let key = format!(
                "prompt:{}:{}",
                s.generation,
                hex::encode(f["request_id"].to_string())
            );
            if request["subtype"] != "can_use_tool" {
                return rt.item(&s.id,&key,json!({"kind":"status","text":"Unsupported Claude control request. Interrupt this turn to continue."}));
            }
            let mut body = json!({"kind":"approval","title":request["tool_name"],"detail":serde_json::to_string_pretty(&request["input"]).unwrap_or_default(),"options":[{"id":"allow","label":"Allow once"},{"id":"deny","label":"Deny"}],"resolution":{"state":"pending","selectedOptionId":null},"request":f["request_id"],"input":request["input"],"generation":s.generation});
            if request["tool_name"] == "AskUserQuestion" {
                let questions:Vec<_>=request["input"]["questions"].as_array().ok_or_else(||unavailable("Invalid Claude question"))?.iter().enumerate().map(|(i,q)| {
                    let options:Vec<_>=q["options"].as_array().into_iter().flatten().enumerate().map(|(j,o)|json!({"id":j.to_string(),"label":o["label"],"description":o["description"]})).collect();
                    json!({"id":i.to_string(),"question":q["question"],"header":q["header"],"multiSelect":q["multiSelect"],"options":options,"freeTextQuestionId":i.to_string()})
                }).collect();
                body["kind"] = json!("question");
                body["questions"] = json!(questions);
                body["question"] = json!("Claude questions");
            }
            rt.item(&s.id, &key, body)
        }
        // Claude Code's suggested next prompt after a turn (ADR 0413); a
        // turn that already started makes it stale.
        Some("prompt_suggestion") => {
            let text = f["suggestion"]
                .as_str()
                .and_then(crate::prediction::one_line);
            rt.update(&s.id, |s| {
                if s.state != "running" {
                    s.suggestion_state = if text.is_some() { "ready" } else { "empty" }.into();
                    s.suggestion = text.unwrap_or_default();
                }
            })
        }
        Some("control_cancel_request") => {
            let key = format!(
                "prompt:{}:{}",
                s.generation,
                hex::encode(f["request_id"].to_string())
            );
            if let Some(item) = rt.items(&s.id)?.iter().find(|i| i["itemId"] == key) {
                let mut body = item["body"].clone();
                body["resolution"]["state"] = json!("cancelled");
                rt.item(&s.id, &key, body)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
pub(super) fn response(
    s: &Session,
    body: &Value,
    option: Option<&str>,
    reply: PromptReply<'_>,
) -> Result<Value, Error> {
    let response = if body["kind"] == "question" {
        let questions = body["questions"]
            .as_array()
            .ok_or_else(|| unavailable("Unsupported question"))?;
        let PromptReply::Answers(answers) = reply else {
            return Err(Error::Invalid("Answer each question".into()));
        };
        if questions.len() != answers.len() {
            return Err(Error::Invalid("Answer each question exactly once".into()));
        }
        let mut mapped = serde_json::Map::new();
        for q in questions {
            let found: Vec<_> = answers
                .iter()
                .filter(|a| Some(a.question_id.as_str()) == q["id"].as_str())
                .collect();
            if found.len() != 1 {
                return Err(Error::Invalid("Question changed".into()));
            }
            let answer = found[0];
            let options = &answer.option_ids;
            if q["multiSelect"] != true && options.len() > 1 {
                return Err(Error::Invalid("Choose one option".into()));
            }
            let mut labels = Vec::new();
            for option in options {
                let offered = q["options"]
                    .as_array()
                    .and_then(|opts| opts.iter().find(|o| o["id"] == *option))
                    .ok_or_else(|| Error::Invalid("Unknown answer option".into()))?;
                labels.push(string(offered, "label")?);
            }
            let other = answer.text.as_str();
            if !other.is_empty() {
                if q["freeTextQuestionId"].is_null() || other.len() > 64 * 1024 {
                    return Err(Error::Invalid(
                        "Free text is unavailable or too long".into(),
                    ));
                }
                labels.push(other.into());
            }
            if labels.is_empty() {
                return Err(Error::Invalid("An answer is required".into()));
            }
            if s.agent == "codex" {
                mapped.insert(string(q, "id")?, json!({"answers":labels}));
            } else {
                mapped.insert(string(q, "question")?, json!(labels.join(", ")));
            }
        }
        if s.agent == "codex" {
            json!({"answers":mapped})
        } else {
            let mut input = body["input"].clone();
            input["answers"] = json!(mapped);
            json!({"behavior":"allow","updatedInput":input})
        }
    } else {
        let option = option.ok_or_else(|| Error::Invalid("Choose an approval option".into()))?;
        if !body["options"]
            .as_array()
            .is_some_and(|opts| opts.iter().any(|o| o["id"] == option))
        {
            return Err(Error::Invalid("Option was not offered".into()));
        }
        if s.agent == "codex" {
            json!({"decision":option})
        } else if option == "allow" {
            json!({"behavior":"allow","updatedInput":body["input"]})
        } else {
            json!({"behavior":"deny","message":"Denied by the user"})
        }
    };
    Ok(if s.agent == "codex" {
        json!({"id":body["request"],"result":response})
    } else {
        json!({"type":"control_response","response":{"subtype":"success","request_id":body["request"],"response":response}})
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn session(
        agent: &str,
    ) -> (
        tempfile::TempDir,
        tempfile::TempDir,
        Arc<NativeRuntime>,
        String,
    ) {
        let journal = tempfile::tempdir().unwrap();
        let cwd = tempfile::tempdir().unwrap();
        let programs = HashMap::from([(agent.to_string(), std::env::current_exe().unwrap())]);
        let rt = NativeRuntime::with_programs(journal.path(), programs).unwrap();
        let id = rt
            .create(
                cwd.path().to_str().unwrap(),
                agent,
                "usage",
                &HashMap::new(),
                &CreateOptions::default(),
            )
            .unwrap();
        (journal, cwd, rt, id)
    }
    fn send(rt: &NativeRuntime, id: &str, frame: Value) {
        event(rt, &rt.session(id).unwrap(), &frame).unwrap();
    }
    fn footers(rt: &NativeRuntime, id: &str) -> Vec<muster_proto::v1::TurnUsage> {
        let (messages, _) = render::project(id, &rt.items(id).unwrap()).unwrap();
        messages
            .into_iter()
            .filter(|m| m.kind == "turn_summary")
            .map(|m| m.usage.unwrap())
            .collect()
    }
    fn tokens(u: &muster_proto::v1::TurnUsage) -> (u64, u64, u64, u64, u64) {
        (
            u.input_tokens,
            u.cache_read_tokens,
            u.cache_write_tokens,
            u.output_tokens,
            u.request_count,
        )
    }
    fn price(model: &str, counts: [u64; 4], hour: u64) -> f64 {
        crate::usage::request_cost(model, "", counts, hour).unwrap()
    }
    /// ADR 0413: usage a composer sample reports between turns is noted,
    /// so a later repeat is not a new request, but never added to a turn.
    #[test]
    fn a_composer_sample_is_not_the_users_turn() {
        let (_journal, _cwd, rt, id) = session("codex");
        rt.update(&id, |s| {
            s.provider_id = "thread-1".into();
            s.usage_model = "gpt-5.5".into();
        })
        .unwrap();
        let usage = |turn: &str, total: u64, input: u64, output: u64| {
            json!({"method":"thread/tokenUsage/updated","params":{"threadId":"thread-1","turnId":turn,
                "tokenUsage":{"total":{"totalTokens":total},
                "last":{"inputTokens":input,"outputTokens":output,"totalTokens":input + output}}}})
        };
        let done = |turn: &str| json!({"method":"turn/completed","params":{"threadId":"thread-1","turn":{"id":turn,"status":"completed"}}});
        send(&rt, &id, usage("t1", 1_000, 900, 100));
        send(&rt, &id, done("t1"));
        rt.update(&id, |s| s.sampling = true).unwrap();
        send(&rt, &id, usage("t1", 3_000, 1_900, 100));
        rt.update(&id, |s| s.sampling = false).unwrap();
        send(&rt, &id, usage("t2", 3_000, 1_900, 100));
        send(&rt, &id, usage("t2", 3_500, 400, 100));
        send(&rt, &id, done("t2"));
        let footers = footers(&rt, &id);
        assert_eq!(tokens(&footers[0]), (900, 0, 0, 100, 1));
        assert_eq!(tokens(&footers[1]), (400, 0, 0, 100, 1));
        assert_eq!(
            rt.item_body(&id, "usage:t1").unwrap().unwrap()["requests"],
            1
        );
    }

    /// ADR 0413: Claude Code's suggestion follows a finished turn; one that
    /// arrives while a turn runs is stale, and a send clears it.
    #[test]
    fn claude_prompt_suggestions_follow_a_finished_turn() {
        let (_journal, _cwd, rt, id) = session("claude");
        rt.update(&id, |s| {
            s.generation = "live".into();
            s.state = "running".into();
        })
        .unwrap();
        let suggestion =
            |text: &str| json!({"type":"prompt_suggestion","suggestion":text,"uuid":"s"});
        send(&rt, &id, suggestion("stale"));
        assert_eq!(rt.suggestion(&id), Default::default());
        send(
            &rt,
            &id,
            json!({"type":"result","subtype":"success","is_error":false,"uuid":"r1"}),
        );
        send(&rt, &id, suggestion("  Run the\ntests "));
        assert_eq!(
            rt.suggestion(&id),
            ("Run the tests".to_owned(), "ready".to_owned())
        );
        rt.update(&id, |s| s.state = "running".into()).unwrap();
        assert_eq!(rt.suggestion(&id), Default::default());
        rt.update(&id, |s| {
            s.state = "completed".into();
            s.clear_suggestion();
        })
        .unwrap();
        assert_eq!(rt.suggestion(&id), Default::default());
    }

    #[test]
    fn codex_turn_usage_counts_and_prices_each_request_once() {
        let (_journal, _cwd, rt, id) = session("codex");
        rt.update(&id, |s| {
            s.provider_id = "thread-1".into();
            s.usage_model = "gpt-5.5".into();
        })
        .unwrap();
        let usage = |turn: &str, total: u64, input: u64, cached: u64, output: u64| {
            json!({"method":"thread/tokenUsage/updated","params":{"threadId":"thread-1","turnId":turn,
                "tokenUsage":{"total":{"totalTokens":total},
                "last":{"inputTokens":input,"cachedInputTokens":cached,"outputTokens":output,"totalTokens":input + output}}}})
        };
        let done = |turn: &str| json!({"method":"turn/completed","params":{"threadId":"thread-1","turn":{"id":turn,"status":"completed"}}});
        // Two requests each below gpt-5.5's 272k context tier, together above it.
        send(&rt, &id, usage("t1", 210_000, 200_000, 150_000, 10_000));
        send(&rt, &id, usage("t1", 210_000, 200_000, 150_000, 10_000));
        send(&rt, &id, usage("t1", 420_000, 200_000, 150_000, 10_000));
        // Another thread's usage (a subagent) is not this turn's.
        send(
            &rt,
            &id,
            json!({"method":"thread/tokenUsage/updated","params":{"threadId":"child","turnId":"t1",
                "tokenUsage":{"total":{"totalTokens":999},"last":{"inputTokens":900,"outputTokens":99}}}}),
        );
        send(&rt, &id, done("t1"));
        // The next response starts by repeating the totals and the previous request.
        send(&rt, &id, usage("t2", 420_000, 200_000, 150_000, 10_000));
        send(&rt, &id, usage("t2", 431_000, 10_000, 0, 1_000));
        send(&rt, &id, done("t2"));
        let footers = footers(&rt, &id);
        assert_eq!(footers.len(), 2);
        assert_eq!(footers[0].model, "gpt-5.5");
        assert_eq!(tokens(&footers[0]), (400_000, 300_000, 0, 20_000, 2));
        let one = price("gpt-5.5", [200_000, 10_000, 150_000, 0], 0);
        assert!((footers[0].cost_usd - 2.0 * one).abs() < 1e-9);
        assert!(footers[0].cost_usd < price("gpt-5.5", [400_000, 20_000, 300_000, 0], 0));
        assert!(footers[0].cost_known && footers[0].cost_source == "estimated");
        assert_eq!(tokens(&footers[1]), (10_000, 0, 0, 1_000, 1));
    }
    #[test]
    fn claude_turn_usage_prices_each_response() {
        let (_journal, _cwd, rt, id) = session("claude");
        let model = "claude-haiku-5-5";
        send(
            &rt,
            &id,
            json!({"type":"system","subtype":"init","session_id":"claude-1","model":model}),
        );
        // Streaming reports a response's usage at its start and its output at its end.
        send(
            &rt,
            &id,
            json!({"type":"stream_event","event":{"type":"message_start","message":{"id":"m1","model":model,
                "usage":{"input_tokens":10_000,"cache_read_input_tokens":50_000,"cache_creation_input_tokens":0,"output_tokens":1}}}}),
        );
        send(
            &rt,
            &id,
            json!({"type":"stream_event","event":{"type":"message_delta","usage":{"output_tokens":500}}}),
        );
        let assistant = |message: &str, usage: Value| {
            json!({"type":"assistant","message":{"id":message,"model":model,"usage":usage,
                "content":[{"type":"text","text":"Done"}]}})
        };
        send(
            &rt,
            &id,
            assistant(
                "m1",
                json!({"input_tokens":10_000,"cache_read_input_tokens":50_000,"output_tokens":500}),
            ),
        );
        send(
            &rt,
            &id,
            assistant(
                "m2",
                json!({"input_tokens":5_000,"cache_read_input_tokens":40_000,"cache_creation_input_tokens":15_000,
                "cache_creation":{"ephemeral_1h_input_tokens":15_000},"output_tokens":300}),
            ),
        );
        let result = |uuid: &str, turns: u64, usage: Value| json!({"type":"result","subtype":"success","is_error":false,"uuid":uuid,"num_turns":turns,"usage":usage});
        // The result's totals are not used when the responses were seen.
        send(
            &rt,
            &id,
            result("r1", 2, json!({"input_tokens":1,"output_tokens":1})),
        );
        // A CLI that reports no per-response usage: the result's totals price
        // exactly while they stay below every context tier.
        send(
            &rt,
            &id,
            result(
                "r2",
                1,
                json!({"input_tokens":20,"output_tokens":10,"cache_read_input_tokens":70,
                "cache_creation_input_tokens":10,"cache_creation":{"ephemeral_1h_input_tokens":10}}),
            ),
        );
        send(
            &rt,
            &id,
            result("r3", 3, json!({"input_tokens":150_000,"output_tokens":10})),
        );
        let footers = footers(&rt, &id);
        assert_eq!(footers.len(), 3);
        assert_eq!(footers[0].model, model);
        assert_eq!(tokens(&footers[0]), (120_000, 90_000, 15_000, 800, 2));
        let expected = price(model, [60_000, 500, 50_000, 0], 0)
            + price(model, [60_000, 300, 40_000, 15_000], 15_000);
        assert!((footers[0].cost_usd - expected).abs() < 1e-12);
        assert!(footers[0].cost_usd < price(model, [120_000, 800, 90_000, 15_000], 15_000));
        assert_eq!(tokens(&footers[1]), (100, 70, 10, 10, 1));
        assert!(
            (footers[1].cost_usd - price(model, [100, 10, 70, 10], 10)).abs() < 1e-12,
            "1-hour cache writes use their own rate"
        );
        assert!(footers[1].first_request_cache_hit_known);
        assert_eq!(footers[1].cache_hit_percent, 70.0);
        assert_eq!(tokens(&footers[2]), (150_000, 0, 0, 10, 3));
        assert!(footers[2].tokens_known && !footers[2].cost_known);
        assert_eq!(footers[2].cost_source, "unavailable");
    }
}
