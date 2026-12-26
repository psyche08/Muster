//! Drives one AX agent backend for the acceptance harness
//! (tests/harness/ax_backend): JSON commands on stdin, one JSON reply per
//! line. It calls the platform adapter directly, so it applies none of
//! musterd's admission rules: point it only at the harness's own fixtures.
//!
//! `cargo run -p muster-platform --example ax_backend -- <native|cua>`

#[cfg(target_os = "macos")]
fn main() {
    use muster_agent::ax_agent::{Act, Acted, Backend, Capture, Handle, Node};
    use muster_agent::native_key::Key;
    use serde_json::{Value, json};
    use std::io::{BufRead, Write};
    use std::time::{Duration, Instant};

    let name = std::env::args().nth(1).unwrap_or_default();
    let backend = Backend::parse(&name).expect("usage: ax_backend <native|cua>");
    let os = muster_platform::macos::ax_agent::backend(backend);
    assert!(os.trusted(), "Accessibility is not granted to this binary");
    let shown = |index: usize, node: &Node| {
        json!({
            "index": index, "depth": node.depth, "role": node.role, "subrole": node.subrole,
            "title": node.title, "description": node.description, "value": node.value,
            "identifier": node.identifier, "placeholder": node.placeholder,
            "enabled": node.enabled, "focused": node.focused, "selected": node.selected,
            "actions": node.actions, "value_settable": node.value_settable,
            "secure": node.is_secure(),
        })
    };
    let mut kept: Option<Capture> = None;
    let mut out = std::io::stdout().lock();
    for line in std::io::stdin().lock().lines() {
        let line = line.expect("stdin");
        let command: Value = serde_json::from_str(&line).expect("one JSON object per line");
        let pid = command["pid"].as_u64().unwrap_or_default() as u32;
        let index = command["index"].as_u64().unwrap_or_default() as usize;
        let handle: Option<Handle> = kept.as_ref().and_then(|c| c.handles.get(index)).cloned();
        let front = os.frontmost();
        let started = Instant::now();
        let mut reply = match (command["op"].as_str().unwrap_or_default(), handle) {
            ("capture", _) => {
                let max = command["max"].as_u64().unwrap_or(2_000) as usize;
                let budget = Duration::from_millis(command["budget_ms"].as_u64().unwrap_or(5_000));
                let captured = os.capture(pid, max, budget);
                let us = started.elapsed().as_micros() as u64;
                match captured {
                    Ok(capture) => {
                        let nodes: Vec<Value> = if command["quiet"].as_bool() == Some(true) {
                            Vec::new()
                        } else {
                            let nodes = capture.nodes.iter().enumerate();
                            nodes.map(|(i, node)| shown(i, node)).collect()
                        };
                        let reply = json!({
                            "ok": true, "us": us, "window": capture.window,
                            "complete": capture.complete, "count": capture.nodes.len(),
                            "nodes": nodes,
                        });
                        kept = Some(capture);
                        reply
                    }
                    Err(error) => json!({ "ok": false, "us": us, "error": error }),
                }
            }
            ("read", Some(handle)) => match os.read(&handle) {
                Ok(node) => json!({ "ok": true, "node": shown(index, &node) }),
                Err(error) => json!({ "ok": false, "error": error }),
            },
            ("focused", Some(handle)) => json!({ "ok": os.focused(pid, &handle) }),
            ("act", Some(handle)) => {
                let text = command["text"].as_str().unwrap_or_default();
                let act = match command["act"].as_str().unwrap_or_default() {
                    "press" => Act::Press,
                    "focus" => Act::Focus,
                    "set" => Act::SetValue(text.to_owned()),
                    "key" => Act::Key(Key::parse(text).expect("a key name")),
                    other => panic!("unknown act {other:?}"),
                };
                match os.act(pid, &handle, &act) {
                    Acted::Applied { value } => json!({ "status": "applied", "value": value }),
                    Acted::NotDone(why) => json!({ "status": "not_done", "why": why }),
                    Acted::Unknown(why) => json!({ "status": "unknown", "why": why }),
                }
            }
            (op, None) => json!({ "ok": false, "error": format!("{op}: no such element") }),
            (op, _) => json!({ "ok": false, "error": format!("unknown op {op:?}") }),
        };
        if reply.get("us").is_none() {
            reply["us"] = json!(started.elapsed().as_micros() as u64);
        }
        reply["took_foreground"] = json!(front != Some(pid) && os.frontmost() == Some(pid));
        writeln!(out, "{reply}")
            .and_then(|()| out.flush())
            .expect("stdout");
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("the AX agent backends are macOS only");
}
