//! Native provider frames -> revisioned CLI journal, wholly in Rust.
use super::*;
use crate::model::MessageKind;
use base64::{Engine, engine::general_purpose::STANDARD};
/// Journals one provider frame. `Some` is a reply the child needs at once:
/// the answer to a request Muster cannot put to the person (ADR 0008).
pub(super) fn event(rt: &NativeRuntime, s: &Session, f: &Value) -> Result<Option<Value>, Error> {
    if s.agent == "codex" {
        codex(rt, s, f)
    } else {
        claude(rt, s, f)
    }
}
fn message(role: &str, text: &str) -> Value {
    json!({"kind":"message","role":role,"blocks":[{"type":"text","text":text}]})
}
fn status(text: &str) -> Value {
    json!({"kind":"status","text":text})
}
fn image_block(preview: Option<crate::model::Preview>) -> Value {
    json!({"type":"image-ref","alt":if preview.is_some() {"Image"} else {crate::inline_image::UNAVAILABLE},
        "originalSha256":preview.as_ref().map(|p| STANDARD.encode(p.sha256)),
        "previewJpeg":preview.map(|p| STANDARD.encode(p.jpeg))})
}
/// A tool's output as the journal keeps it: at most its last 64 KiB, so one
/// long command never outgrows a journal item (ADR 0008).
fn output(text: &str, truncated: bool) -> Value {
    const KEEP: usize = 64 * 1024;
    if text.len() <= KEEP {
        return json!({"head":text,"truncated":truncated});
    }
    let mut start = text.len() - KEEP;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    json!({"head":&text[start..],"truncated":true})
}
/// Ends the provider retry notice still open, when its turn ends.
fn clear_retry(rt: &NativeRuntime, s: &Session) -> Result<(), Error> {
    if s.retry.is_empty() {
        return Ok(());
    }
    rt.item(
        &s.id,
        &s.retry,
        json!({"kind":"status","text":"","cleared":true}),
    )?;
    rt.update(&s.id, |s| s.retry.clear())
}
/// One retry notice per turn, replaced by each later retry (ADR 0008).
fn retry(rt: &NativeRuntime, s: &Session, key: String, text: &str) -> Result<(), Error> {
    let key = if s.retry.is_empty() {
        let open = key.clone();
        rt.update(&s.id, |s| s.retry = open)?;
        key
    } else {
        s.retry.clone()
    };
    rt.item(&s.id, &key, status(text))
}
fn codex(rt: &NativeRuntime, s: &Session, f: &Value) -> Result<Option<Value>, Error> {
    let method = f["method"].as_str().unwrap_or_default();
    let p = &f["params"];
    // A subagent's request is the person's to answer too (ADR 0008).
    if f.get("id").is_some() && !method.is_empty() {
        return codex_request(rt, s, f, method, p);
    }
    // A resolution names its request by id alone, whichever thread asked.
    if method == "serverRequest/resolved" {
        let key = format!(
            "prompt:{}:{}",
            s.generation,
            hex::encode(p["requestId"].to_string())
        );
        rt.cancel_request(&s.id, Some(&key), p["threadId"].as_str())?;
        return Ok(None);
    }
    // A child's subagent notifications must not change its root turn or prompts.
    if p["threadId"]
        .as_str()
        .is_some_and(|thread| thread != s.provider_id)
    {
        return Ok(None);
    }
    codex_notification(rt, s, method, p).map(|()| None)
}
/// A Codex server request: a prompt the person answers, or, for one Muster
/// cannot show, an immediate refusal so the turn goes on (ADR 0008).
fn codex_request(
    rt: &NativeRuntime,
    s: &Session,
    f: &Value,
    method: &str,
    p: &Value,
) -> Result<Option<Value>, Error> {
    let key = format!(
        "prompt:{}:{}",
        s.generation,
        hex::encode(f["id"].to_string())
    );
    // An RPC ID belongs to this process generation. Re-delivery after a
    // viewer switch must neither revise an identical card nor resurrect a
    // consumed one. A distinct turn may reuse an ID after it has settled.
    let previous = rt.item_body(&s.id, &key)?;
    let refuse = |text: String, reply: Value| -> Result<Option<Value>, Error> {
        rt.item(&s.id, &key, status(&text))?;
        Ok(Some(reply))
    };
    let mut body = json!({"resolution":{"state":"pending","selectedOptionId":null},"generation":s.generation,"request":f["id"],"method":method});
    for field in ["threadId", "turnId", "itemId"] {
        body[field] = p[field].clone();
    }
    if let Some(old) = &previous
        && old["resolution"]["state"].is_string()
        && old["resolution"]["state"] != "pending"
        && (old["turnId"] == p["turnId"] || p["turnId"].is_null() || p["turnId"] != s.turn)
    {
        return Ok(None);
    }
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
        "item/permissions/requestApproval" => {
            body["kind"] = json!("approval");
            body["title"] = json!("Grant permissions");
            let requested = serde_json::to_string_pretty(&p["permissions"]).unwrap_or_default();
            body["detail"] = json!(
                match p["reason"].as_str().filter(|r| !r.trim().is_empty()) {
                    Some(reason) => format!("{reason}\n{requested}"),
                    None => requested,
                }
            );
            body["permissions"] = p["permissions"].clone();
            body["options"] = json!([
                {"id":"turn","label":"Allow for this turn"},
                {"id":"session","label":"Allow for this session"},
                {"id":"deny","label":"Deny"},
            ]);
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
        "mcpServer/elicitation/request" => {
            let server = crate::text::clip(p["serverName"].as_str().unwrap_or("An MCP server"), 80);
            let message = p["message"].as_str().unwrap_or_default();
            match p["mode"].as_str() {
                Some("url") => {
                    body["kind"] = json!("approval");
                    body["title"] = json!(format!("{server} asks you to open a link"));
                    body["detail"] = json!(format!(
                        "{message}\n{}",
                        p["url"].as_str().unwrap_or_default()
                    ));
                    body["options"] = json!([
                        {"id":"accept","label":"Done"},
                        {"id":"decline","label":"Decline"},
                        {"id":"cancel","label":"Cancel"},
                    ]);
                }
                mode => {
                    match form_questions(&p["requestedSchema"]).filter(|_| mode == Some("form")) {
                        Some(questions) => {
                            body["kind"] = json!("question");
                            body["question"] = json!(if message.is_empty() {
                                format!("{server} asks")
                            } else {
                                message.to_owned()
                            });
                            body["questions"] = json!(questions);
                        }
                        None => {
                            return refuse(
                                format!(
                                    "{server} asked for a form Muster cannot show; Muster declined it."
                                ),
                                json!({"id":f["id"],"result":{"action":"decline"}}),
                            );
                        }
                    }
                }
            }
        }
        _ => {
            return refuse(
                format!("Unsupported CLI request: {method}. Muster declined it."),
                json!({"id":f["id"],"error":{"code":-32601,"message":format!("Muster does not support {method}")}}),
            );
        }
    }
    // A subagent asks on its own thread; the person answers it the same way.
    if p["threadId"]
        .as_str()
        .is_some_and(|thread| thread != s.provider_id)
    {
        for field in ["title", "question"] {
            if let Some(text) = body[field].as_str() {
                body[field] = json!(format!("Subagent: {text}"));
            }
        }
    }
    if let Some(old) = previous
        && old["resolution"]["state"] == "pending"
    {
        if old != body {
            // Conflicting use of a live callback ID cannot be disambiguated.
            return Err(unavailable("Codex reused an outstanding request ID"));
        }
        return Ok(None);
    }
    rt.item(&s.id, &key, body).map(|()| None)
}
/// The fields of an MCP form as questions: strings and numbers typed,
/// booleans and enums chosen. `None` when a field is of another shape;
/// such a form is declined (ADR 0008).
fn form_questions(schema: &Value) -> Option<Vec<Value>> {
    let fields = schema["properties"].as_object()?;
    if fields.is_empty() || fields.len() > 16 {
        return None;
    }
    let mut questions = Vec::new();
    for (name, field) in fields {
        let title = field["title"]
            .as_str()
            .filter(|t| !t.is_empty())
            .unwrap_or(name);
        let prompt = field["description"]
            .as_str()
            .filter(|d| !d.is_empty())
            .unwrap_or(title);
        // (value, label) of each choice.
        let titled = |options: &Value| -> Option<Vec<(Value, String)>> {
            options
                .as_array()?
                .iter()
                .map(|o| Some((json!(o["const"].as_str()?), o["title"].as_str()?.to_owned())))
                .collect()
        };
        let named = |values: &Value, names: &Value| -> Option<Vec<(Value, String)>> {
            values
                .as_array()?
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let label = names[i].as_str().or(v.as_str())?.to_owned();
                    Some((v.clone(), label))
                })
                .collect()
        };
        let (choices, multi, typed) = match field["type"].as_str()? {
            "string" if field["enum"].is_array() => {
                (named(&field["enum"], &field["enumNames"])?, false, false)
            }
            "string" if field["oneOf"].is_array() => (titled(&field["oneOf"])?, false, false),
            "string" | "number" | "integer" => (Vec::new(), false, true),
            "boolean" => (
                vec![(json!(true), "Yes".into()), (json!(false), "No".into())],
                false,
                false,
            ),
            "array" if field["items"]["enum"].is_array() => {
                (named(&field["items"]["enum"], &Value::Null)?, true, false)
            }
            "array" if field["items"]["anyOf"].is_array() => {
                (titled(&field["items"]["anyOf"])?, true, false)
            }
            _ => return None,
        };
        if choices.len() > 32 {
            return None;
        }
        let options: Vec<_> = choices
            .iter()
            .enumerate()
            .map(|(i, (value, label))| json!({"id":i.to_string(),"label":label,"value":value}))
            .collect();
        questions.push(json!({"id":name,"question":prompt,"header":title,"multiSelect":multi,
            "options":options,"type":field["type"],"freeTextQuestionId":if typed {json!(name)} else {Value::Null}}));
    }
    Some(questions)
}
fn codex_notification(
    rt: &NativeRuntime,
    s: &Session,
    method: &str,
    p: &Value,
) -> Result<(), Error> {
    let turn = p["turnId"].as_str().unwrap_or(&s.turn);
    match method {
        "turn/started" => rt.update(&s.id, |s| { s.turn = p["turn"]["id"].as_str().unwrap_or_default().into(); s.state = "running".into(); s.clear_suggestion(); }),
        "turn/completed" => {
            rt.update(&s.id, |s| { s.state = match p["turn"]["status"].as_str() { Some("completed")=>"completed", Some("interrupted")=>"interrupted", _=>"unverifiable" }.into(); s.turn.clear(); })?;
            rt.cancel_prompts(&s.id)?;
            clear_retry(rt, s)?;
            let turn = p["turn"]["id"].as_str().unwrap_or("unknown");
            let mut body = json!({"kind":"turn","state":p["turn"]["status"],"error":p["turn"]["error"]});
            // The turn's usage travels with its boundary (ADR 0010).
            if let Some(usage) = rt.item_body(&s.id, &format!("usage:{turn}"))? {
                body["usage"] = usage;
            }
            rt.item(&s.id,&format!("turn:{turn}"),body)?;
            // The next prompt the composer suggests (ADR 0010).
            if p["turn"]["status"] == "completed" {
                rt.want_sample(&s.id, p["turn"]["id"].as_str().unwrap_or_default());
            }
            Ok(())
        }
        "thread/tokenUsage/updated" => codex_usage(rt, s, p),
        "item/started" | "item/completed" => codex_item(rt, s, method, p),
        "item/agentMessage/delta" | "item/plan/delta" | "item/reasoning/summaryTextDelta" => {
            let key=format!("{turn}:{}",p["itemId"].as_str().unwrap_or("message"));
            let mut body=rt.item_body(&s.id,&key)?.unwrap_or_else(||message(if method.contains("reasoning"){"reasoning"}else{"assistant"},""));
            let text=format!("{}{}",body["blocks"][0]["text"].as_str().unwrap_or_default(),p["delta"].as_str().unwrap_or_default());body["blocks"][0]["text"]=json!(text);rt.item(&s.id,&key,body)
        }
        // A running command's output as it streams.
        "item/commandExecution/outputDelta" => {
            let key = format!("{turn}:{}", p["itemId"].as_str().unwrap_or("item"));
            let Some(mut body) = rt.item_body(&s.id, &key)?.filter(|b| b["kind"] == "tool-call") else {
                return Ok(());
            };
            let head = format!(
                "{}{}",
                body["output"]["head"].as_str().unwrap_or_default(),
                p["delta"].as_str().unwrap_or_default()
            );
            body["output"] = output(&head, body["output"]["truncated"] == true);
            rt.item(&s.id, &key, body)
        }
        "turn/plan/updated" => rt.item(
            &s.id,
            &format!("plan:{turn}"),
            json!({"kind":"plan","steps":p["plan"],"explanation":p["explanation"]}),
        ),
        "turn/diff/updated"=>rt.item(&s.id,&format!("diff:{turn}"),json!({"kind":"diff","path":"Turn changes","patch":{"head":p["diff"],"truncated":false}})),
        "error" => {
            let text = diagnostic::error_text(&p["error"]).unwrap_or_else(||"CLI agent reported an error; inspect its sign-in, limits and configuration.".into());
            // A failure Codex retries is one notice per turn, not one error
            // per attempt; the turn's end clears it (ADR 0008).
            if p["willRetry"] == true {
                retry(rt, s, format!("retry:{turn}"), &format!("Reconnecting… ({text})"))
            } else {
                rt.item(&s.id, &format!("error:{}", random()), status(&text))
            }
        }
        "warning" | "guardianWarning" => {
            let text = crate::text::clip(p["message"].as_str().unwrap_or_default().trim(), 2000);
            if text.is_empty() {
                return Ok(());
            }
            rt.item(&s.id, &format!("warning:{}", random()), status(&format!("Warning: {text}")))
        }
        // Repeated by each child the session starts: one line per notice.
        "configWarning" | "deprecationNotice" => {
            let summary = p["summary"].as_str().unwrap_or_default().trim();
            if summary.is_empty() {
                return Ok(());
            }
            let mut text = format!("{}: {summary}", if method == "configWarning" { "Configuration warning" } else { "Deprecated" });
            if let Some(details) = p["details"].as_str().map(str::trim).filter(|d| !d.is_empty()) {
                text.push('\n');
                text.push_str(details);
            }
            let text = crate::text::clip(&text, 2000);
            use sha2::Digest;
            let key = format!("notice:{}", hex::encode(&sha2::Sha256::digest(text.as_bytes())[..8]));
            rt.item(&s.id, &key, status(&text))
        }
        "model/rerouted" => {
            let model = |field: &str| crate::text::clip(p[field].as_str().unwrap_or("unknown model"), 80);
            let mut text = format!("Model rerouted: {} → {}", model("fromModel"), model("toModel"));
            if let Some(reason) = p["reason"].as_str() {
                text.push_str(&format!(" ({})", crate::text::clip(reason, 80)));
            }
            rt.item(&s.id, &format!("rerouted:{turn}"), status(&text))
        }
        _ => Ok(()),
    }
}
fn codex_item(rt: &NativeRuntime, s: &Session, method: &str, p: &Value) -> Result<(), Error> {
    let item = &p["item"];
    let key = format!(
        "{}:{}",
        p["turnId"].as_str().unwrap_or(&s.turn),
        item["id"].as_str().unwrap_or("item")
    );
    let cwd = Path::new(&s.cwd);
    let body = match item["type"].as_str() {
        Some("userMessage") => {
            // The send receipt already records the user's text.
            let blocks: Vec<_> = item["content"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|b| matches!(b["type"].as_str(), Some("localImage" | "image")))
                .take(crate::inline_image::MAX_PREVIEWS)
                .map(|b| image_block(crate::inline_image::codex(b, Some(cwd))))
                .collect();
            if blocks.is_empty() {
                return Ok(());
            }
            json!({"kind":"message","role":"user","blocks":blocks})
        }
        Some("imageView") => {
            json!({"kind":"message","role":"system","blocks":[image_block(crate::inline_image::codex(item, Some(cwd)))]})
        }
        Some("functionCallOutput" | "sleep" | "subAgentActivity" | "hookPrompt") => {
            let Some(m) = crate::codex_history::project(&key, item, 0, None) else {
                return Ok(());
            };
            if m.kind == MessageKind::ToolResult {
                json!({"kind":"message","role":"tool","blocks":[{"type":"tool-result","text":m.text,"toolUseId":item["id"]}]})
            } else {
                message(m.role.as_str(), &m.text)
            }
        }
        Some("agentMessage") => {
            // Questions asked without waiting: the person answers in a later turn.
            if method == "item/completed"
                && let Some(questions) = async_questions(s, item)
            {
                rt.item(&s.id, &format!("question:{key}"), questions)?;
            }
            message("assistant", item["text"].as_str().unwrap_or_default())
        }
        Some("plan") => message("assistant", item["text"].as_str().unwrap_or_default()),
        Some("reasoning") => message(
            "reasoning",
            &item["summary"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .unwrap_or_default(),
        ),
        Some("commandExecution") => {
            json!({"kind":"tool-call","name":"shell","callId":key,"input":item["command"],"state":if item["exitCode"].as_i64().is_some_and(|code| code != 0) { json!("failed") } else { item["status"].clone() },"output":output(item["aggregatedOutput"].as_str().unwrap_or_default(), false)})
        }
        // Shown as the history reader shows a file change: the edits named,
        // then their patch (ADR 0008).
        Some("fileChange") => {
            let Some((title, patch)) = crate::codex_history::file_change(item, Some(cwd)) else {
                return rt.item(&s.id, &key, status("Unsupported Codex item: fileChange"));
            };
            let mut body = json!({"kind":"tool-call","name":"diff","callId":key,"input":title,"state":item["status"]});
            if !patch.is_empty() {
                body["output"] =
                    json!({"head":crate::text::clip(&patch, 32 * 1024),"truncated":false});
            }
            body
        }
        Some("mcpToolCall") => {
            let tool = item["tool"].as_str().unwrap_or("tool");
            let failed = item["error"].is_object() || item["result"]["isError"] == true;
            let mut body = json!({"kind":"tool-call","name":tool,"callId":key,"input":item["arguments"],
                "state":if failed { json!("failed") } else { item["status"].clone() }});
            if let Some(result) = crate::codex_history::mcp_result(item, tool) {
                body["output"] = output(&result, false);
            }
            body
        }
        Some("dynamicToolCall") => {
            let tool = item["tool"].as_str().unwrap_or("tool");
            let mut body = json!({"kind":"tool-call","name":tool,"callId":key,"input":item["arguments"],
                "state":if item["success"] == false { json!("failed") } else { item["status"].clone() }});
            if let Some(parts) = item["contentItems"].as_array() {
                let text: Vec<String> = parts
                    .iter()
                    .map(|part| match part["type"].as_str() {
                        Some("inputText") => part["text"].as_str().unwrap_or_default().to_owned(),
                        Some("inputImage") => "[image]".into(),
                        Some("inputAudio") => "[audio]".into(),
                        _ => "[content]".into(),
                    })
                    .collect();
                body["output"] = output(&text.join("\n"), false);
            }
            body
        }
        _ => return codex_projected(rt, s, &key, item),
    };
    rt.item(&s.id, &key, body)
}
/// An item with no streaming state, shown as the history reader shows it;
/// one it does not know shows its type, never its payload (ADR 0008).
fn codex_projected(rt: &NativeRuntime, s: &Session, key: &str, item: &Value) -> Result<(), Error> {
    let mut item = item.clone();
    // An image generation can carry its picture inline: megabytes of base64.
    if let Some(fields) = item.as_object_mut() {
        fields.remove("result");
    }
    let Some(messages) = crate::codex_history::project_all(key, &item, 0, Some(Path::new(&s.cwd)))
    else {
        let kind = crate::text::clip(item["type"].as_str().unwrap_or("item"), 64);
        return rt.item(
            &s.id,
            key,
            status(&format!("Unsupported Codex item: {kind}")),
        );
    };
    let mut bodies = Vec::new();
    let mut messages = messages.into_iter().peekable();
    while let Some(m) = messages.next() {
        bodies.push(match m.kind {
            MessageKind::ToolCall => {
                let mut body = json!({"kind":"tool-call","name":m.tool_name,"callId":key,"input":m.text,"state":m.tool_status});
                if let Some(result) = messages.next_if(|r| r.kind == MessageKind::ToolResult) {
                    body["output"] = output(&result.text, false);
                }
                body
            }
            MessageKind::ToolResult => {
                json!({"kind":"message","role":"tool","blocks":[{"type":"tool-result","text":m.text,"toolUseId":key}]})
            }
            _ => {
                let role = if m.phase == "reasoning" { "reasoning" } else { m.role.as_str() };
                let mut blocks = vec![json!({"type":"text","text":m.text})];
                blocks.extend(m.preview_jpegs.into_iter().map(|jpeg| image_block(Some(jpeg))));
                json!({"kind":"message","role":role,"blocks":blocks})
            }
        });
    }
    for (i, body) in bodies.into_iter().enumerate() {
        let key = if i == 0 {
            key.to_owned()
        } else {
            format!("{key}:{i}")
        };
        rt.item(&s.id, &key, body)?;
    }
    Ok(())
}
/// The questions an agent message asks without waiting for them
/// (`delivery: async`). They stay open after the turn: the person's answer
/// is the next message (ADR 0008).
fn async_questions(s: &Session, item: &Value) -> Option<Value> {
    let call = item["id"].as_str()?;
    let parsed = crate::questions::parse(item, call, &s.id)?;
    let questions: Vec<Value> = parsed
        .questions
        .iter()
        .map(|q| {
            let options: Vec<Value> = q
                .options
                .iter()
                .map(|o| json!({"id":o.id,"label":o.label,"description":o.description}))
                .collect();
            json!({"id":q.id,"question":q.prompt,"header":q.header,"multiSelect":q.multi_select,
                "options":options,"freeTextQuestionId":q.id})
        })
        .collect();
    Some(
        json!({"kind":"question","async":true,"question":"Agent questions","questions":questions,
        "call":call,"resolution":{"state":"open","selectedOptionId":null},"generation":s.generation}),
    )
}
/// A turn's usage as the journal keeps it (ADR 0010): token sums, the request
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
    // turn (ADR 0010): its total is noted, never added.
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
/// The API index of the next block of message `id`: Claude Code sends each
/// block of a response in an `assistant` frame of its own (ADR 0008).
fn claude_next_block(s: &Session, id: &str) -> usize {
    s.claude_blocks
        .iter()
        .rev()
        .find(|(message, _)| message == id)
        .map_or(0, |(_, n)| *n)
}
fn set_claude_blocks(s: &mut Session, id: &str, n: usize) {
    s.claude_blocks.retain(|(message, _)| message != id);
    s.claude_blocks.push((id.to_owned(), n));
    let excess = s.claude_blocks.len().saturating_sub(16);
    s.claude_blocks.drain(..excess);
}
/// Whether a journaled block is the same block as a new one, so the new one
/// may replace it: a streamed text by its final text, a tool call by itself.
fn same_block(old: &Value, new: &Value) -> bool {
    match (old["kind"].as_str(), new["kind"].as_str()) {
        (Some("tool-call"), Some("tool-call")) => old["callId"] == new["callId"],
        (Some("message"), Some("message")) => old["role"] == new["role"],
        _ => false,
    }
}
fn claude(rt: &NativeRuntime, s: &Session, f: &Value) -> Result<Option<Value>, Error> {
    // A subagent's frames: one activity line under the call that started it,
    // never the main message's stream (ADR 0008).
    if matches!(
        f["type"].as_str(),
        Some("assistant" | "user" | "stream_event")
    ) && let Some(parent) = f["parent_tool_use_id"].as_str().filter(|p| !p.is_empty())
    {
        return claude_subagent(rt, s, f, parent).map(|()| None);
    }
    match f["type"].as_str() {
        Some("control_request") => claude_control(rt, s, f),
        _ => claude_frame(rt, s, f).map(|()| None),
    }
}
/// A subagent's progress, as Claude Code's transcripts keep it apart from
/// the conversation: its latest step and how many it took.
fn claude_subagent(rt: &NativeRuntime, s: &Session, f: &Value, parent: &str) -> Result<(), Error> {
    if f["type"] != "assistant" {
        return Ok(());
    }
    let steps: Vec<String> = f["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|block| match block["type"].as_str() {
            Some("tool_use") => block["name"].as_str().map(|n| crate::text::clip(n, 80)),
            Some("text") => block["text"]
                .as_str()
                .and_then(|t| t.lines().find(|l| !l.trim().is_empty()))
                .map(|l| crate::text::clip(l.trim(), 120)),
            _ => None,
        })
        .collect();
    let Some(latest) = steps.last() else {
        return Ok(());
    };
    let key = format!("subagent:{parent}");
    let mut body = match rt.item_body(&s.id, &key)? {
        Some(body) => body,
        None => {
            // Named after the call that started it, when the journal has it.
            let items = rt.items(&s.id)?;
            let call = items
                .iter()
                .rev()
                .find(|i| i["body"]["kind"] == "tool-call" && i["body"]["callId"] == parent);
            let input = call.map(|i| &i["body"]["input"]);
            let name = input
                .and_then(|i| i["description"].as_str().or(i["subagent_type"].as_str()))
                .filter(|n| !n.trim().is_empty())
                .map_or_else(|| "agent".to_owned(), |n| crate::text::clip(n.trim(), 80));
            json!({"kind":"status","agentId":name,"steps":0})
        }
    };
    let count = body["steps"].as_u64().unwrap_or(0) + steps.len() as u64;
    body["steps"] = json!(count);
    body["text"] = json!(format!(
        "{latest} · {count} step{}",
        if count == 1 { "" } else { "s" }
    ));
    rt.item(&s.id, &key, body)
}
/// Claude's control requests: a tool permission or question is the
/// person's; any other is refused at once so the turn does not wait for an
/// answer that never comes (ADR 0008).
fn claude_control(rt: &NativeRuntime, s: &Session, f: &Value) -> Result<Option<Value>, Error> {
    let request = &f["request"];
    let key = format!(
        "prompt:{}:{}",
        s.generation,
        hex::encode(f["request_id"].to_string())
    );
    if request["subtype"] != "can_use_tool" {
        let subtype = crate::text::clip(request["subtype"].as_str().unwrap_or("unknown"), 64);
        rt.item(
            &s.id,
            &key,
            status(&format!(
                "Unsupported Claude control request: {subtype}. Muster declined it."
            )),
        )?;
        return Ok(Some(
            json!({"type":"control_response","response":{"subtype":"error",
            "request_id":f["request_id"],"error":format!("Muster does not support {subtype}")}}),
        ));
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
    rt.item(&s.id, &key, body).map(|()| None)
}
fn claude_frame(rt: &NativeRuntime, s: &Session, f: &Value) -> Result<(), Error> {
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
                    rt.update(&s.id, |s| {
                        set_claude_blocks(s, &message_id, 0);
                        s.stream_message = message_id;
                    })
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
        Some("system") => match f["subtype"].as_str().unwrap_or_default() {
            "init" => {
                let id = string(f, "session_id")?;
                if !s.provider_id.is_empty() && id != s.provider_id {
                    return Err(Error::Conflict(crate::display!(
                        agent_errors::CLAUDE_RESUMED_DIFFERENT_SESSION
                    )));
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
            // Progress Claude Code reports while it works, and records with
            // nothing to show: not transcript content.
            "hook_started" | "hook_progress" | "hook_response" | "status" | "task_started"
            | "task_progress" | "files_persisted" | "stop_hook_summary" | "turn_duration"
            | "alive_before_init" => Ok(()),
            // What a local slash command printed.
            "local_command_output" => {
                let text =
                    crate::text::clip(f["content"].as_str().unwrap_or_default().trim(), 16 * 1024);
                if text.is_empty() {
                    return Ok(());
                }
                rt.item(
                    &s.id,
                    &format!(
                        "system:{}",
                        f["uuid"].as_str().map_or_else(random, str::to_owned)
                    ),
                    message("system", &text),
                )
            }
            subtype => {
                let key = format!(
                    "system:{}",
                    f["uuid"].as_str().map_or_else(random, str::to_owned)
                );
                match crate::claude::system_notice(f) {
                    Some(text) if subtype == "api_retry" => {
                        retry(rt, s, format!("retry:{key}"), &text)
                    }
                    Some(text) => rt.item(&s.id, &key, status(&text)),
                    // A notice this Muster does not know: its name, never its payload.
                    None => rt.item(
                        &s.id,
                        &key,
                        status(&format!("Claude Code: {}", crate::text::clip(subtype, 64))),
                    ),
                }
            }
        },
        Some("assistant" | "user") => {
            let assistant = f["type"] == "assistant";
            if assistant {
                let message = &f["message"];
                claude_message_usage(
                    rt,
                    s,
                    message["id"].as_str().unwrap_or_default(),
                    message["model"].as_str().unwrap_or_default(),
                    &message["usage"],
                )?;
            }
            let id = f["message"]["id"]
                .as_str()
                .or(f["uuid"].as_str())
                .unwrap_or("message");
            // Blocks are numbered across the message's frames, as the stream
            // numbers them, so each frame's block lands on its streamed copy.
            let numbered = f["message"]["id"].as_str().filter(|_| assistant);
            let first = numbered.map_or(0, |m| claude_next_block(s, m));
            let content = f["message"]["content"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            for (offset, block) in content.iter().enumerate() {
                let mut key = format!("{id}:{}", first + offset);
                let body = match block["type"].as_str() {
                    Some("image") => {
                        json!({"kind":"message","role":f["type"],"blocks":[image_block(crate::inline_image::claude(block))]})
                    }
                    Some("fallback") => message("system", &crate::claude_cards::fallback(block)),
                    Some("text") if assistant => {
                        message("assistant", block["text"].as_str().unwrap_or_default())
                    }
                    Some("thinking") => {
                        message("reasoning", block["thinking"].as_str().unwrap_or_default())
                    }
                    Some("tool_use") => {
                        json!({"kind":"tool-call","name":block["name"],"callId":block["id"],"input":block["input"],"state":"running"})
                    }
                    // Text, loaded tools (`tool_reference`) and images, as
                    // the transcript reader shows them (ADR 0008).
                    Some("tool_result") => {
                        let text = crate::text::clip(
                            &crate::jsonl::output_text(&block["content"]),
                            64 * 1024,
                        );
                        let mut blocks = vec![
                            json!({"type":"tool-result","toolUseId":block["tool_use_id"],
                            "state":if block["is_error"]==true{"failed"}else{"completed"},"text":text}),
                        ];
                        blocks.extend(
                            block["content"]
                                .as_array()
                                .into_iter()
                                .flatten()
                                .filter(|part| part["type"] == "image")
                                .take(crate::inline_image::MAX_PREVIEWS)
                                .map(|part| image_block(crate::inline_image::claude(part))),
                        );
                        json!({"kind":"message","role":"tool","blocks":blocks})
                    }
                    _ => continue,
                };
                // Never replace another block: a frame out of step with the
                // stream keeps both.
                if let Some(old) = rt.item_body(&s.id, &key)?
                    && !same_block(&old, &body)
                {
                    key = format!(
                        "{key}:{}",
                        block["id"]
                            .as_str()
                            .unwrap_or(block["type"].as_str().unwrap_or("block"))
                    );
                }
                rt.item(&s.id, &key, body)?;
            }
            if let Some(m) = numbered
                && !content.is_empty()
            {
                rt.update(&s.id, |s| set_claude_blocks(s, m, first + content.len()))?;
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
            clear_retry(rt, s)?;
            let mut body =
                json!({"kind":"turn","state":if f["is_error"]==true{"failed"}else{"completed"}});
            // Why it failed: the errors Claude Code lists, else its result text.
            if f["is_error"] == true {
                let errors: Vec<&str> = f["errors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                let detail = if errors.is_empty() {
                    f["result"].as_str().unwrap_or_default().to_owned()
                } else {
                    errors.join("\n")
                };
                if !detail.trim().is_empty() {
                    body["error"] = json!({"message":detail});
                }
            }
            if let Some(usage) = claude_turn_usage(rt, s, f)? {
                body["usage"] = usage;
            }
            rt.item(
                &s.id,
                &format!("turn:{}", f["uuid"].as_str().unwrap_or(&random())),
                body,
            )
        }
        // Claude Code's suggested next prompt after a turn (ADR 0010); a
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
/// One question, the options chosen for it and any typed text.
type Answer<'a> = (&'a Value, Vec<&'a Value>, &'a str);
/// The person's answers to a question prompt, checked against what was
/// offered.
fn answered<'a>(body: &'a Value, reply: PromptReply<'a>) -> Result<Vec<Answer<'a>>, Error> {
    let questions = body["questions"]
        .as_array()
        .ok_or_else(|| unavailable("Unsupported question"))?;
    let PromptReply::Answers(answers) = reply else {
        return Err(Error::Invalid(crate::display!(
            agent_errors::ANSWER_EACH_QUESTION
        )));
    };
    if questions.len() != answers.len() {
        return Err(Error::Invalid(crate::display!(
            agent_errors::ANSWER_EACH_QUESTION_EXACTLY_ONCE
        )));
    }
    let mut out = Vec::new();
    for q in questions {
        let found: Vec<_> = answers
            .iter()
            .filter(|a| Some(a.question_id.as_str()) == q["id"].as_str())
            .collect();
        if found.len() != 1 {
            return Err(Error::Invalid(crate::display!(
                agent_errors::QUESTION_CHANGED
            )));
        }
        let answer = found[0];
        if q["multiSelect"] != true && answer.option_ids.len() > 1 {
            return Err(Error::Invalid(crate::display!(
                agent_errors::CHOOSE_ONE_OPTION
            )));
        }
        let mut chosen = Vec::new();
        for option in &answer.option_ids {
            chosen.push(
                q["options"]
                    .as_array()
                    .and_then(|opts| opts.iter().find(|o| o["id"] == *option))
                    .ok_or_else(|| {
                        Error::Invalid(crate::display!(agent_errors::UNKNOWN_ANSWER_OPTION))
                    })?,
            );
        }
        let other = answer.text.as_str();
        if !other.is_empty() && (q["freeTextQuestionId"].is_null() || other.len() > 64 * 1024) {
            return Err(Error::Invalid(crate::display!(
                agent_errors::FREE_TEXT_UNAVAILABLE_TOO_LONG
            )));
        }
        if chosen.is_empty() && other.is_empty() {
            return Err(Error::Invalid(crate::display!(
                agent_errors::ANSWER_REQUIRED
            )));
        }
        out.push((q, chosen, other));
    }
    Ok(out)
}
/// What one answer reads as: the chosen labels, then any typed text.
fn labels(chosen: &[&Value], other: &str) -> Result<Vec<String>, Error> {
    let mut labels = chosen
        .iter()
        .map(|o| string(o, "label"))
        .collect::<Result<Vec<_>, _>>()?;
    if !other.is_empty() {
        labels.push(other.into());
    }
    Ok(labels)
}
/// An MCP form's content: each field's value in the type it asked for.
fn form_content(answers: &[Answer<'_>]) -> Result<Value, Error> {
    let mut content = serde_json::Map::new();
    for (q, chosen, other) in answers {
        let value = if q["multiSelect"] == true {
            json!(
                chosen
                    .iter()
                    .map(|o| o["value"].clone())
                    .collect::<Vec<_>>()
            )
        } else if let Some(option) = chosen.first() {
            option["value"].clone()
        } else {
            match q["type"].as_str() {
                Some("integer") => json!(other.trim().parse::<i64>().map_err(|_| {
                    Error::Invalid(crate::display!(agent_errors::ENTER_WHOLE_NUMBER))
                })?),
                Some("number") => json!(
                    other
                        .trim()
                        .parse::<f64>()
                        .ok()
                        .filter(|n| n.is_finite())
                        .ok_or_else(|| {
                            Error::Invalid(crate::display!(agent_errors::ENTER_NUMBER))
                        })?
                ),
                _ => json!(other),
            }
        };
        content.insert(string(q, "id")?, value);
    }
    Ok(Value::Object(content))
}
/// The message that answers async questions, in the form Codex reads:
/// `<send_user_message_question_reply>[{questionItemId, question,
/// answer}…]</send_user_message_question_reply>` (ADR 0008).
pub(super) fn async_answer(body: &Value, reply: PromptReply<'_>) -> Result<String, Error> {
    let call = body["call"]
        .as_str()
        .ok_or_else(|| unavailable("Unsupported question"))?;
    let mut replies = Vec::new();
    for (index, (q, chosen, other)) in answered(body, reply)?.into_iter().enumerate() {
        replies.push(json!({
            "questionItemId": json!(["request_user_input_async", call, index]).to_string(),
            "question": q["question"],
            "answer": labels(&chosen, other)?.join(", "),
        }));
    }
    Ok(format!(
        "<send_user_message_question_reply>{}</send_user_message_question_reply>",
        Value::Array(replies)
    ))
}
pub(super) fn response(
    s: &Session,
    body: &Value,
    option: Option<&str>,
    reply: PromptReply<'_>,
) -> Result<Value, Error> {
    let response = if body["kind"] == "question" {
        let answers = answered(body, reply)?;
        if body["method"] == "mcpServer/elicitation/request" {
            json!({"action":"accept","content":form_content(&answers)?})
        } else if s.agent == "codex" {
            let mut mapped = serde_json::Map::new();
            for (q, chosen, other) in &answers {
                mapped.insert(string(q, "id")?, json!({"answers":labels(chosen, other)?}));
            }
            json!({"answers":mapped})
        } else {
            let mut mapped = serde_json::Map::new();
            for (q, chosen, other) in &answers {
                mapped.insert(
                    string(q, "question")?,
                    json!(labels(chosen, other)?.join(", ")),
                );
            }
            let mut input = body["input"].clone();
            input["answers"] = json!(mapped);
            json!({"behavior":"allow","updatedInput":input})
        }
    } else {
        let option = option
            .ok_or_else(|| Error::Invalid(crate::display!(agent_errors::CHOOSE_APPROVAL_OPTION)))?;
        if !body["options"]
            .as_array()
            .is_some_and(|opts| opts.iter().any(|o| o["id"] == option))
        {
            return Err(Error::Invalid(crate::display!(
                agent_errors::OPTION_NOT_OFFERED
            )));
        }
        if body["method"] == "item/permissions/requestApproval" {
            // Nothing granted is the refusal.
            if option == "deny" {
                json!({"permissions":{},"scope":"turn"})
            } else {
                json!({"permissions":body["permissions"],"scope":option})
            }
        } else if body["method"] == "mcpServer/elicitation/request" {
            json!({"action":option})
        } else if s.agent == "codex" {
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
    /// Journals a frame; the reply the child would get at once, if any.
    fn send(rt: &NativeRuntime, id: &str, frame: Value) -> Option<Value> {
        event(rt, &rt.session(id).unwrap(), &frame).unwrap()
    }
    fn rows(
        rt: &NativeRuntime,
        id: &str,
    ) -> (
        Vec<muster_proto::v1::AgentMessage>,
        Vec<muster_proto::v1::PendingInteraction>,
    ) {
        render::project(id, &rt.items(id).unwrap()).unwrap()
    }
    fn codex_session() -> (
        tempfile::TempDir,
        tempfile::TempDir,
        Arc<NativeRuntime>,
        String,
    ) {
        let (journal, cwd, rt, id) = session("codex");
        rt.update(&id, |s| {
            s.provider_id = "thread-1".into();
            s.generation = "g1".into();
            s.turn = "t1".into();
        })
        .unwrap();
        (journal, cwd, rt, id)
    }
    fn item(method: &str, item: Value) -> Value {
        json!({"method":method,"params":{"threadId":"thread-1","turnId":"t1","item":item}})
    }
    fn request(id: u64, method: &str, params: Value) -> Value {
        let mut params = params;
        params["threadId"] = params.get("threadId").cloned().unwrap_or(json!("thread-1"));
        json!({"id":id,"method":method,"params":params})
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
    /// ADR 0010: usage a composer sample reports between turns is noted,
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

    /// ADR 0010: Claude Code's suggestion follows a finished turn; one that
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

    #[test]
    fn claude_blocks_of_one_message_keep_their_stream_index() {
        let (_journal, _cwd, rt, id) = session("claude");
        let stream = |event: Value| json!({"type":"stream_event","event":event});
        send(
            &rt,
            &id,
            stream(json!({"type":"message_start","message":{"id":"m1","model":"m","usage":{}}})),
        );
        send(
            &rt,
            &id,
            stream(
                json!({"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}),
            ),
        );
        send(
            &rt,
            &id,
            stream(
                json!({"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"pla"}}),
            ),
        );
        // Claude Code sends each finished block in an `assistant` frame of its own.
        let frame = |block: Value| json!({"type":"assistant","message":{"id":"m1","model":"m","content":[block]}});
        send(
            &rt,
            &id,
            frame(json!({"type":"thinking","thinking":"plan"})),
        );
        send(
            &rt,
            &id,
            stream(
                json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}),
            ),
        );
        send(&rt, &id, frame(json!({"type":"text","text":"hi"})));
        send(
            &rt,
            &id,
            stream(
                json!({"type":"content_block_start","index":2,"content_block":{"type":"tool_use","id":"t1","name":"Read","input":{}}}),
            ),
        );
        send(
            &rt,
            &id,
            frame(json!({"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"a.txt"}})),
        );
        send(
            &rt,
            &id,
            json!({"type":"user","uuid":"u1","message":{"role":"user","content":[
            {"type":"tool_result","tool_use_id":"t1","content":"contents"}]}}),
        );
        // A redacted block still takes its index in the next message.
        send(
            &rt,
            &id,
            stream(json!({"type":"message_start","message":{"id":"m2","model":"m","usage":{}}})),
        );
        send(
            &rt,
            &id,
            json!({"type":"assistant","message":{"id":"m2","content":[{"type":"redacted_thinking","data":"x"}]}}),
        );
        send(
            &rt,
            &id,
            stream(
                json!({"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}),
            ),
        );
        send(
            &rt,
            &id,
            stream(
                json!({"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"do"}}),
            ),
        );
        send(
            &rt,
            &id,
            json!({"type":"assistant","message":{"id":"m2","content":[{"type":"text","text":"done"}]}}),
        );
        let (messages, _) = rows(&rt, &id);
        let shown: Vec<_> = messages
            .iter()
            .map(|m| (m.kind.as_str(), m.phase.as_str(), m.text.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("text", "reasoning", "plan"),
                ("text", "", "hi"),
                ("tool_call", "", r#"{"file_path":"a.txt"}"#),
                ("tool_result", "", "contents"),
                ("text", "", "done"),
            ]
        );
        assert_eq!(messages[2].tool_call_id, "t1");
        assert_eq!(messages[3].tool_call_id, "t1");
    }
    #[test]
    fn a_claude_frame_out_of_step_never_replaces_another_block() {
        let (_journal, _cwd, rt, id) = session("claude");
        send(
            &rt,
            &id,
            json!({"type":"stream_event","event":{"type":"message_start","message":{"id":"m1","usage":{}}}}),
        );
        send(
            &rt,
            &id,
            json!({"type":"stream_event","event":{"type":"content_block_start","index":0,
            "content_block":{"type":"tool_use","id":"t9","name":"Bash","input":{}}}}),
        );
        send(
            &rt,
            &id,
            json!({"type":"assistant","message":{"id":"m1","content":[{"type":"text","text":"before"}]}}),
        );
        let (messages, _) = rows(&rt, &id);
        assert_eq!(messages.len(), 2);
        assert_eq!(messages[0].tool_call_id, "t9");
        assert_eq!(messages[1].text, "before");
    }
    #[test]
    fn claude_subagent_frames_are_one_tagged_activity_line() {
        let (_journal, _cwd, rt, id) = session("claude");
        send(
            &rt,
            &id,
            json!({"type":"stream_event","event":{"type":"message_start","message":{"id":"m1","usage":{}}}}),
        );
        send(
            &rt,
            &id,
            json!({"type":"assistant","message":{"id":"m1","content":[
            {"type":"tool_use","id":"toolu_A","name":"Agent","input":{"description":"Survey the notes","prompt":"p"}}]}}),
        );
        let sub = |block: Value| json!({"type":"assistant","parent_tool_use_id":"toolu_A","message":{"id":"sub1","content":[block]}});
        // A subagent's stream never becomes the main message's.
        send(
            &rt,
            &id,
            json!({"type":"stream_event","parent_tool_use_id":"toolu_A",
            "event":{"type":"message_start","message":{"id":"sub1","usage":{}}}}),
        );
        assert_eq!(rt.session(&id).unwrap().stream_message, "m1");
        send(&rt, &id, sub(json!({"type":"text","text":"child\nmore"})));
        send(
            &rt,
            &id,
            sub(json!({"type":"tool_use","id":"c1","name":"Grep","input":{}})),
        );
        send(
            &rt,
            &id,
            json!({"type":"user","parent_tool_use_id":"toolu_A","message":{"role":"user","content":[
            {"type":"tool_result","tool_use_id":"c1","content":"hidden"}]}}),
        );
        send(
            &rt,
            &id,
            json!({"type":"assistant","parent_tool_use_id":null,"message":{"id":"m1","content":[{"type":"text","text":"parent"}]}}),
        );
        let (messages, _) = rows(&rt, &id);
        let texts: Vec<_> = messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                r#"{"description":"Survey the notes","prompt":"p"}"#,
                "[Subagent Survey the notes]\nGrep · 2 steps",
                "parent",
            ]
        );
    }
    #[test]
    fn claude_system_frames_failures_and_loaded_tools_are_shown() {
        let (_journal, _cwd, rt, id) = session("claude");
        let system = |subtype: &str, extra: Value| {
            let mut frame =
                json!({"type":"system","subtype":subtype,"uuid":format!("u-{subtype}")});
            frame
                .as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            frame
        };
        send(
            &rt,
            &id,
            system("hook_started", json!({"hook_name":"SessionStart"})),
        );
        send(&rt, &id, system("status", json!({"status":"compacting"})));
        send(
            &rt,
            &id,
            system(
                "compact_boundary",
                json!({"compact_metadata":{"trigger":"auto","pre_tokens":120_000}}),
            ),
        );
        send(
            &rt,
            &id,
            system("future_notice", json!({"payload":{"secret":"not shown"}})),
        );
        send(
            &rt,
            &id,
            system(
                "local_command_output",
                json!({"content":"Total cost: $0.00"}),
            ),
        );
        send(
            &rt,
            &id,
            system(
                "api_retry",
                json!({"attempt":1,"max_retries":10,"error_status":529}),
            ),
        );
        send(
            &rt,
            &id,
            system(
                "api_retry",
                json!({"uuid":"u-retry-2","attempt":2,"max_retries":10,"error_status":529}),
            ),
        );
        send(
            &rt,
            &id,
            json!({"type":"assistant","message":{"id":"m1","content":[
            {"type":"tool_use","id":"s1","name":"ToolSearch","input":{"query":"read"}}]}}),
        );
        send(
            &rt,
            &id,
            json!({"type":"user","uuid":"u2","message":{"role":"user","content":[
            {"type":"tool_result","tool_use_id":"s1","content":[{"type":"tool_reference","tool_name":"Read"}]}]}}),
        );
        send(
            &rt,
            &id,
            json!({"type":"result","subtype":"error_during_execution","is_error":true,"uuid":"r1","errors":["boom"]}),
        );
        let (messages, _) = rows(&rt, &id);
        let texts: Vec<_> = messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "Context compacted (auto, 120k tokens before)",
                "Claude Code: future_notice",
                "Total cost: $0.00",
                r#"{"query":"read"}"#,
                "Loaded tools: Read",
                "Turn: failed\nboom",
            ],
            "the retry notice ends with its turn"
        );
        assert_eq!(messages[4].tool_status, "completed");
        assert!(rt.session(&id).unwrap().retry.is_empty());
    }
    #[test]
    fn claude_control_requests_muster_cannot_answer_are_refused_at_once() {
        let (_journal, _cwd, rt, id) = session("claude");
        rt.update(&id, |s| s.generation = "g1".into()).unwrap();
        let reply = send(
            &rt,
            &id,
            json!({"type":"control_request","request_id":"r7","request":{"subtype":"mcp_message","server_name":"x"}}),
        );
        assert_eq!(
            reply,
            Some(
                json!({"type":"control_response","response":{"subtype":"error","request_id":"r7",
                "error":"Muster does not support mcp_message"}})
            )
        );
        let (messages, pending) = rows(&rt, &id);
        assert!(pending.is_empty());
        assert_eq!(
            messages[0].text,
            "Unsupported Claude control request: mcp_message. Muster declined it."
        );
        let asked = send(
            &rt,
            &id,
            json!({"type":"control_request","request_id":"r8","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}),
        );
        assert_eq!(asked, None);
        assert_eq!(rows(&rt, &id).1.len(), 1);
    }
    #[test]
    fn codex_items_without_stream_state_read_as_history_shows_them() {
        let (_journal, _cwd, rt, id) = codex_session();
        let big = "A".repeat(2 * 1024 * 1024);
        for frame in [
            item(
                "item/completed",
                json!({"type":"webSearch","id":"w","query":"weather","action":{"type":"search","query":"weather"},"results":[{"title":"t","url":"https://example.com"}]}),
            ),
            item(
                "item/completed",
                json!({"type":"contextCompaction","id":"c"}),
            ),
            item(
                "item/completed",
                json!({"type":"imageGeneration","id":"g","status":"completed","revisedPrompt":"a cat","result":big}),
            ),
            item(
                "item/completed",
                json!({"type":"futureItem","id":"f","secret":"payload"}),
            ),
        ] {
            send(&rt, &id, frame);
        }
        let journal = serde_json::to_string(&rt.items(&id).unwrap()).unwrap();
        assert!(
            !journal.contains("AAAA"),
            "an inline image never reaches the journal"
        );
        assert!(
            !journal.contains("payload"),
            "an unknown item's payload is never shown"
        );
        let (messages, _) = rows(&rt, &id);
        assert!(messages.iter().all(|m| !m.text.contains("\"type\":")));
        let texts: Vec<_> = messages.iter().map(|m| m.text.as_str()).collect();
        assert!(texts.contains(&"weather"));
        assert!(texts.contains(&"Context compacted"));
        assert!(texts.contains(&"Unsupported Codex item: futureItem"));
    }
    #[test]
    fn codex_tool_outputs_and_file_changes_are_readable() {
        let (_journal, _cwd, rt, id) = codex_session();
        let root = rt.session(&id).unwrap().cwd;
        send(
            &rt,
            &id,
            item(
                "item/started",
                json!({"type":"mcpToolCall","id":"m","server":"s","tool":"lookup","arguments":{"q":1},"status":"inProgress","result":null}),
            ),
        );
        assert_eq!(
            rows(&rt, &id).0.len(),
            1,
            "a running call has no output yet"
        );
        send(
            &rt,
            &id,
            item(
                "item/completed",
                json!({"type":"mcpToolCall","id":"m","server":"s","tool":"lookup","arguments":{"q":1},"status":"completed",
            "result":{"content":[{"type":"text","text":"ok"}]}}),
            ),
        );
        send(
            &rt,
            &id,
            item(
                "item/completed",
                json!({"type":"mcpToolCall","id":"e","server":"s","tool":"lookup","arguments":{},"status":"failed",
            "result":null,"error":{"message":"denied"}}),
            ),
        );
        send(
            &rt,
            &id,
            item(
                "item/completed",
                json!({"type":"dynamicToolCall","id":"d","tool":"render","arguments":{},"status":"completed","success":true,
            "contentItems":[{"type":"inputText","text":"drawn"},{"type":"inputImage","imageUrl":"data:image/png;base64,AA"}]}),
            ),
        );
        send(
            &rt,
            &id,
            item(
                "item/completed",
                json!({"type":"commandExecution","id":"x","command":"echo \"hi\"","status":"completed","exitCode":0,"aggregatedOutput":"hi\n"}),
            ),
        );
        send(
            &rt,
            &id,
            item(
                "item/completed",
                json!({"type":"fileChange","id":"p","status":"completed",
            "changes":[{"path":format!("{root}/notes.txt"),"kind":{"type":"update","move_path":null},"diff":"@@ -1 +1 @@\n-a\n+b\n"}]}),
            ),
        );
        let (messages, _) = rows(&rt, &id);
        let shown: Vec<_> = messages
            .iter()
            .map(|m| (m.kind.as_str(), m.tool_status.as_str(), m.text.as_str()))
            .collect();
        assert_eq!(shown[0], ("tool_call", "completed", r#"{"q":1}"#));
        assert_eq!(shown[1], ("tool_result", "completed", "lookup: ok"));
        assert_eq!(
            shown[3],
            ("tool_result", "failed", "lookup (error): denied")
        );
        assert_eq!(shown[5], ("tool_result", "completed", "drawn\n[image]"));
        assert_eq!(
            shown[6],
            ("tool_call", "completed", "echo \"hi\""),
            "a command reads as typed"
        );
        assert_eq!(shown[8], ("tool_call", "completed", "Edited notes.txt"));
        assert_eq!(messages[9].tool_name, "diff");
        assert!(
            messages[9]
                .text
                .starts_with("diff --git a/notes.txt b/notes.txt\n")
        );
    }
    #[test]
    fn codex_streams_command_output_plans_and_notices() {
        let (_journal, _cwd, rt, id) = codex_session();
        let note = |method: &str, params: Value| json!({"method":method,"params":params});
        send(
            &rt,
            &id,
            item(
                "item/started",
                json!({"type":"commandExecution","id":"x","command":"make","status":"inProgress"}),
            ),
        );
        for delta in ["build", "ing\n"] {
            send(
                &rt,
                &id,
                note(
                    "item/commandExecution/outputDelta",
                    json!({"threadId":"thread-1","turnId":"t1","itemId":"x","delta":delta}),
                ),
            );
        }
        send(
            &rt,
            &id,
            note(
                "turn/plan/updated",
                json!({"threadId":"thread-1","turnId":"t1","explanation":null,
            "plan":[{"step":"Read [notes]","status":"completed"},{"step":"Write","status":"inProgress"},{"step":"Check","status":"pending"}]}),
            ),
        );
        send(
            &rt,
            &id,
            note(
                "warning",
                json!({"message":"Disk nearly full","threadId":null}),
            ),
        );
        for _ in 0..2 {
            send(
                &rt,
                &id,
                note(
                    "configWarning",
                    json!({"summary":"Unknown key","details":"line 3"}),
                ),
            );
        }
        send(
            &rt,
            &id,
            note("deprecationNotice", json!({"summary":"Old flag"})),
        );
        send(
            &rt,
            &id,
            note(
                "model/rerouted",
                json!({"threadId":"thread-1","turnId":"t1","fromModel":"a","toModel":"b","reason":"highRiskCyberActivity"}),
            ),
        );
        // Another thread's notice is not this session's.
        send(
            &rt,
            &id,
            note("warning", json!({"message":"child","threadId":"child"})),
        );
        let (messages, _) = rows(&rt, &id);
        let texts: Vec<_> = messages.iter().map(|m| m.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "make",
                "building\n",
                "- ✓ Read \\[notes\\]\n- ◉ Write\n- ○ Check",
                "Warning: Disk nearly full",
                "Configuration warning: Unknown key\nline 3",
                "Deprecated: Old flag",
                "Model rerouted: a → b (highRiskCyberActivity)",
            ]
        );
        assert_eq!(messages[2].kind, "provider_card");
        assert_eq!(messages[2].tool_name, crate::claude_cards::PLAN);
    }
    #[test]
    fn codex_retries_are_one_notice_that_ends_with_the_turn() {
        let (_journal, _cwd, rt, id) = codex_session();
        let error = |retry: bool| json!({"method":"error","params":{"threadId":"thread-1","turnId":"t1","willRetry":retry,"error":{"message":"stream disconnected"}}});
        send(&rt, &id, error(true));
        send(&rt, &id, error(true));
        let (messages, _) = rows(&rt, &id);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].text, "Reconnecting… (stream disconnected)");
        send(
            &rt,
            &id,
            json!({"method":"turn/completed","params":{"threadId":"thread-1","turn":{"id":"t1","status":"completed"}}}),
        );
        let (messages, _) = rows(&rt, &id);
        assert_eq!(messages.len(), 1);
        assert_eq!(messages[0].text, "Turn: completed");
    }
    #[test]
    fn switching_viewers_preserves_card_identity_and_terminal_state() {
        let (_journal, _cwd, rt, id) = codex_session();
        let card = request(
            7,
            "item/commandExecution/requestApproval",
            json!({"turnId":"t1","itemId":"item","command":"echo fixture"}),
        );
        send(&rt, &id, card.clone());
        let (_, pending) = rows(&rt, &id);
        assert_eq!(pending.len(), 1);
        send(&rt, &id, card.clone());
        let resolved = |thread: &str| json!({"method":"serverRequest/resolved","params":{"threadId":thread,"requestId":7}});
        send(&rt, &id, resolved("different"));
        assert_eq!(rows(&rt, &id).1, pending);
        send(&rt, &id, resolved("thread-1"));
        send(&rt, &id, card);
        assert!(rows(&rt, &id).1.is_empty());
    }
    #[test]
    fn codex_requests_are_answered_or_refused() {
        let (_journal, _cwd, rt, id) = codex_session();
        let s = || rt.session(&id).unwrap();
        // Permissions: granted for the turn or the session, or nothing granted.
        assert_eq!(
            send(
                &rt,
                &id,
                request(
                    1,
                    "item/permissions/requestApproval",
                    json!({"turnId":"t1","itemId":"i","cwd":"/w","startedAtMs":1,
            "reason":"Needs network","permissions":{"network":{"enabled":true}}})
                )
            ),
            None
        );
        // A URL elicitation is an approval; a flat form is questions.
        send(
            &rt,
            &id,
            request(
                2,
                "mcpServer/elicitation/request",
                json!({"serverName":"docs","mode":"url","message":"Sign in","url":"https://example.com/a","elicitationId":"e"}),
            ),
        );
        send(
            &rt,
            &id,
            request(
                3,
                "mcpServer/elicitation/request",
                json!({"serverName":"docs","mode":"form","message":"Details",
            "requestedSchema":{"type":"object","properties":{
                "name":{"type":"string","title":"Name"},
                "count":{"type":"integer"},
                "ok":{"type":"boolean","title":"Proceed"},
                "size":{"type":"string","enum":["s","l"],"enumNames":["Small","Large"]}}}}),
            ),
        );
        // A subagent's request is shown, not dropped.
        send(
            &rt,
            &id,
            request(
                4,
                "item/commandExecution/requestApproval",
                json!({"threadId":"child","turnId":"c1","itemId":"x","command":"ls"}),
            ),
        );
        let (_, pending) = rows(&rt, &id);
        assert_eq!(pending.len(), 4);
        assert_eq!(
            pending[0].options,
            ["Allow for this turn", "Allow for this session", "Deny"]
        );
        assert!(
            pending[1]
                .prompt
                .starts_with("docs asks you to open a link\nSign in\nhttps://example.com/a")
        );
        assert_eq!(pending[2].questions.len(), 4);
        assert!(pending[3].prompt.starts_with("Subagent: Run command"));
        let body = |n: usize| rt.items(&id).unwrap()[n]["body"].clone();
        assert_eq!(
            response(&s(), &body(0), Some("turn"), PromptReply::Answers(&[])).unwrap(),
            json!({"id":1,"result":{"permissions":{"network":{"enabled":true}},"scope":"turn"}})
        );
        assert_eq!(
            response(&s(), &body(0), Some("deny"), PromptReply::Answers(&[])).unwrap(),
            json!({"id":1,"result":{"permissions":{},"scope":"turn"}})
        );
        assert_eq!(
            response(&s(), &body(1), Some("accept"), PromptReply::Answers(&[])).unwrap(),
            json!({"id":2,"result":{"action":"accept"}})
        );
        let answer = |q: &str, options: &[&str], text: &str| QuestionAnswer {
            question_id: q.into(),
            option_ids: options.iter().map(|o| o.to_string()).collect(),
            text: text.into(),
        };
        let answers = [
            answer("name", &[], "Ada"),
            answer("count", &[], " 3 "),
            answer("ok", &["0"], ""),
            answer("size", &["1"], ""),
        ];
        assert_eq!(
            response(&s(), &body(2), None, PromptReply::Answers(&answers)).unwrap(),
            json!({"id":3,"result":{"action":"accept","content":{"name":"Ada","count":3,"ok":true,"size":"l"}}})
        );
        let mut wrong = answers.clone();
        wrong[1] = answer("count", &[], "three");
        assert!(response(&s(), &body(2), None, PromptReply::Answers(&wrong)).is_err());
        // What Muster cannot show is refused at once, so the turn goes on.
        assert_eq!(
            send(
                &rt,
                &id,
                request(
                    5,
                    "mcpServer/elicitation/request",
                    json!({"serverName":"docs","mode":"openai/form","message":"m","requestedSchema":{}})
                )
            ),
            Some(json!({"id":5,"result":{"action":"decline"}}))
        );
        assert_eq!(
            send(
                &rt,
                &id,
                request(
                    6,
                    "mcpServer/elicitation/request",
                    json!({"serverName":"docs","mode":"form","message":"m",
                "requestedSchema":{"type":"object","properties":{"nested":{"type":"object"}}}})
                )
            ),
            Some(json!({"id":6,"result":{"action":"decline"}}))
        );
        assert_eq!(
            send(&rt, &id, request(7, "item/tool/call", json!({"tool":"x"}))),
            Some(
                json!({"id":7,"error":{"code":-32601,"message":"Muster does not support item/tool/call"}})
            )
        );
        let (messages, pending) = rows(&rt, &id);
        assert_eq!(pending.len(), 4);
        assert!(
            messages
                .iter()
                .any(|m| m.text == "docs asked for a form Muster cannot show; Muster declined it.")
        );
        assert!(
            messages
                .iter()
                .any(|m| m.text == "Unsupported CLI request: item/tool/call. Muster declined it.")
        );
    }
    #[test]
    fn codex_async_questions_stay_open_until_the_next_message() {
        let (_journal, _cwd, rt, id) = codex_session();
        send(
            &rt,
            &id,
            item(
                "item/completed",
                json!({"type":"agentMessage","id":"ask","text":"I need a choice.","delivery":"async",
            "questions":[{"title":"Which view?","options":["Daily","Weekly"]}]}),
            ),
        );
        send(
            &rt,
            &id,
            json!({"method":"turn/completed","params":{"threadId":"thread-1","turn":{"id":"t1","status":"completed"}}}),
        );
        let (_, pending) = rows(&rt, &id);
        assert_eq!(pending.len(), 1, "the turn's end does not retire it");
        assert_eq!(pending[0].questions[0].prompt, "Which view?");
        let items = rt.items(&id).unwrap();
        let question = items
            .iter()
            .find(|i| i["itemId"] == "question:t1:ask")
            .unwrap();
        let answers = [QuestionAnswer {
            question_id: "0".into(),
            option_ids: vec!["1".into()],
            text: String::new(),
        }];
        let text = async_answer(&question["body"], PromptReply::Answers(&answers)).unwrap();
        assert_eq!(
            crate::questions::reply_text(&text).as_deref(),
            Some("Weekly")
        );
        assert!(text.contains(r#"\"request_user_input_async\",\"ask\",0"#));
        // The next message answers or passes it by.
        rt.item(
            &id,
            "user:op",
            json!({"kind":"message","role":"user","blocks":[{"type":"text","text":text}]}),
        )
        .unwrap();
        let (messages, pending) = rows(&rt, &id);
        assert!(pending.is_empty());
        assert_eq!(messages.last().unwrap().text, "Weekly");
    }
}
