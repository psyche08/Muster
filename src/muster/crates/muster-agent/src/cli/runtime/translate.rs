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
        "turn/started" => rt.update(&s.id, |s| { s.turn = p["turn"]["id"].as_str().unwrap_or_default().into(); s.state = "running".into(); }),
        "turn/completed" => {
            rt.update(&s.id, |s| { s.state = match p["turn"]["status"].as_str() { Some("completed")=>"completed", Some("interrupted")=>"interrupted", _=>"unverifiable" }.into(); s.turn.clear(); })?;
            rt.cancel_prompts(&s.id)?;
            let turn = p["turn"]["id"].as_str().unwrap_or("unknown");
            let mut body = json!({"kind":"turn","state":p["turn"]["status"],"error":p["turn"]["error"]});
            // The turn's usage travels with its boundary (ADR 0375).
            if let Some(usage) = rt.item_body(&s.id, &format!("usage:{turn}"))? {
                body["usage"] = usage;
            }
            rt.item(&s.id,&format!("turn:{turn}"),body)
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
            let mut body=rt.items(&s.id)?.into_iter().find(|i|i["itemId"]==key).map(|i|i["body"].clone()).unwrap_or_else(||message(if method.contains("reasoning"){"reasoning"}else{"assistant"},""));
            let text=format!("{}{}",body["blocks"][0]["text"].as_str().unwrap_or_default(),p["delta"].as_str().unwrap_or_default());body["blocks"][0]["text"]=json!(text);rt.item(&s.id,&key,body)
        }
        "turn/diff/updated"=>rt.item(&s.id,&format!("diff:{}",p["turnId"].as_str().unwrap_or(&s.turn)),json!({"kind":"diff","path":"Turn changes","patch":{"head":p["diff"],"truncated":false}})),
        "error"=>rt.item(&s.id,&format!("error:{}",random()),json!({"kind":"status","text":diagnostic::error_text(&p["error"]).unwrap_or_else(||"CLI agent reported an error; inspect its sign-in, limits and configuration.".into())})),
        _=>Ok(())
    }
}
/// Sum Codex's per-request `last` usage into the turn's usage item. A repeated
/// notification (the same cumulative total) is not counted twice.
fn codex_usage(rt: &NativeRuntime, s: &Session, p: &Value) -> Result<(), Error> {
    let turn = p["turnId"].as_str().unwrap_or(&s.turn);
    if turn.is_empty() {
        return Ok(());
    }
    let key = format!("usage:{turn}");
    let total = &p["tokenUsage"]["total"]["totalTokens"];
    let last = &p["tokenUsage"]["last"];
    if !total.is_u64() || !last.is_object() {
        return Ok(());
    }
    let mut body = rt.item_body(&s.id, &key)?.unwrap_or_else(
        || json!({"kind":"usage","provider":"codex","input":0,"output":0,"cacheRead":0,"cacheWrite":0,"requests":0}),
    );
    if body["total"] == *total {
        return Ok(());
    }
    let add = |body: &mut Value, field: &str, value: &Value| {
        body[field] = json!(body[field].as_u64().unwrap_or(0) + value.as_u64().unwrap_or(0));
    };
    add(&mut body, "input", &last["inputTokens"]);
    add(&mut body, "output", &last["outputTokens"]);
    add(&mut body, "cacheRead", &last["cachedInputTokens"]);
    add(&mut body, "cacheWrite", &last["cacheWriteInputTokens"]);
    add(&mut body, "requests", &json!(1));
    body["total"] = total.clone();
    body["model"] = json!(s.usage_model);
    body["tier"] = json!(s.usage_tier);
    rt.item(&s.id, &key, body)
}
/// Claude's `result` usage for one turn. Its `input_tokens` excludes cache
/// reads and writes; the shared accounting counts them as input.
fn claude_usage(s: &Session, f: &Value) -> Option<Value> {
    let usage = f["usage"].as_object()?;
    let count = |key: &str| usage.get(key).and_then(Value::as_u64).unwrap_or(0);
    let (read, write) = (
        count("cache_read_input_tokens"),
        count("cache_creation_input_tokens"),
    );
    let model = f["modelUsage"]
        .as_object()
        .filter(|models| models.len() == 1)
        .and_then(|models| models.keys().next().cloned())
        .unwrap_or_else(|| s.usage_model.clone());
    Some(json!({
        "provider": "claude",
        "model": model,
        "tier": usage
            .get("speed")
            .or_else(|| usage.get("service_tier"))
            .and_then(Value::as_str)
            .unwrap_or_default(),
        "input": count("input_tokens") + read + write,
        "output": count("output_tokens"),
        "cacheRead": read,
        "cacheWrite": write,
        "requests": f["num_turns"].as_u64().unwrap_or(1).max(1),
    }))
}
fn claude(rt: &NativeRuntime, s: &Session, f: &Value) -> Result<(), Error> {
    match f["type"].as_str() {
        Some("stream_event") => {
            let event = &f["event"];
            match event["type"].as_str() {
                Some("message_start") => {
                    let message_id = string(&event["message"], "id")?;
                    rt.update(&s.id, |s| s.stream_message = message_id)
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
                    let Some(item) = rt.items(&s.id)?.into_iter().find(|i| i["itemId"] == key)
                    else {
                        return Ok(());
                    };
                    let mut body = item["body"].clone();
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
            rt.update(&s.id, |s| {
                s.provider_id = id;
                if !model.is_empty() {
                    s.usage_model = model;
                }
            })
        }
        Some("assistant" | "user") => {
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
            if let Some(usage) = claude_usage(s, f) {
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
    fn footer(rt: &NativeRuntime, id: &str) -> muster_proto::v1::TurnUsage {
        let (messages, _) = render::project(id, &rt.items(id).unwrap()).unwrap();
        let summaries: Vec<_> = messages
            .iter()
            .filter(|m| m.kind == "turn_summary")
            .collect();
        assert_eq!(summaries.len(), 1);
        summaries[0].usage.clone().unwrap()
    }
    #[test]
    fn codex_turn_usage_counts_each_request_once() {
        let (_journal, _cwd, rt, id) = session("codex");
        rt.update(&id, |s| {
            s.provider_id = "thread-1".into();
            s.usage_model = "gpt-5.5".into();
        })
        .unwrap();
        let usage = |total: u64, input: u64, cached: u64, output: u64| {
            json!({"method":"thread/tokenUsage/updated","params":{"threadId":"thread-1","turnId":"t1",
                "tokenUsage":{"total":{"totalTokens":total},
                "last":{"inputTokens":input,"cachedInputTokens":cached,"outputTokens":output,"totalTokens":input + output}}}})
        };
        // A repeated notification carries the same cumulative total.
        for frame in [
            usage(110, 100, 60, 10),
            usage(110, 100, 60, 10),
            usage(250, 130, 100, 10),
        ] {
            send(&rt, &id, frame);
        }
        // Another thread's usage (a subagent) is not this turn's.
        send(
            &rt,
            &id,
            json!({"method":"thread/tokenUsage/updated","params":{"threadId":"child","turnId":"t1",
                "tokenUsage":{"total":{"totalTokens":999},"last":{"inputTokens":900,"outputTokens":99}}}}),
        );
        send(
            &rt,
            &id,
            json!({"method":"turn/completed","params":{"threadId":"thread-1","turn":{"id":"t1","status":"completed"}}}),
        );
        let usage = footer(&rt, &id);
        assert_eq!(
            (
                usage.model.as_str(),
                usage.input_tokens,
                usage.cache_read_tokens,
                usage.output_tokens,
                usage.request_count
            ),
            ("gpt-5.5", 230, 160, 20, 2)
        );
        assert!(usage.tokens_known && !usage.first_request_cache_hit_known);
    }
    #[test]
    fn claude_result_usage_counts_cache_as_input() {
        let (_journal, _cwd, rt, id) = session("claude");
        send(
            &rt,
            &id,
            json!({"type":"system","subtype":"init","session_id":"claude-1","model":"claude-sonnet-4-6"}),
        );
        send(
            &rt,
            &id,
            json!({"type":"result","subtype":"success","is_error":false,"uuid":"r1","num_turns":1,
                "usage":{"input_tokens":20,"output_tokens":10,"cache_read_input_tokens":70,
                "cache_creation_input_tokens":10,"service_tier":"standard"}}),
        );
        let usage = footer(&rt, &id);
        assert_eq!(
            (
                usage.model.as_str(),
                usage.input_tokens,
                usage.cache_read_tokens,
                usage.cache_write_tokens,
                usage.output_tokens
            ),
            ("claude-sonnet-4-6", 100, 70, 10, 10)
        );
        assert!(usage.cost_known && usage.cost_source == "estimated");
        assert!(usage.first_request_cache_hit_known);
        assert_eq!(usage.cache_hit_percent, 70.0);
    }
}
