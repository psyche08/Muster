//! Observe upstream events before conversion. A transport chunk is not a
//! semantic event. In particular a heartbeat must never commit a route.
use super::{
    Protocol,
    sse::{SseBuffer, split_sse_lines, strip_sse_field},
};
use serde_json::Value;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cached: Option<u64>,
}
impl Usage {
    fn observe(&mut self, v: &Value) {
        let usage = &v["usage"];
        let number = |name: &str| usage[name].as_u64();
        self.input = number("input_tokens")
            .or_else(|| number("prompt_tokens"))
            .or(self.input);
        self.output = number("output_tokens")
            .or_else(|| number("completion_tokens"))
            .or(self.output);
        self.cached = number("cache_read_input_tokens")
            .or_else(|| {
                usage
                    .pointer("/prompt_tokens_details/cached_tokens")
                    .and_then(Value::as_u64)
            })
            .or_else(|| {
                usage
                    .pointer("/input_tokens_details/cached_tokens")
                    .and_then(Value::as_u64)
            })
            .or(self.cached);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    Invalid,
    Temporary,
    Refused,
}

/// This state is specific to one attempt, and is discarded on failover.
pub struct Inspector {
    protocol: Protocol,
    decoder: SseBuffer,
    pub usage: Usage,
    pub content: bool,
    pub finished: bool,
    pub tool: bool,
}
impl Inspector {
    pub fn new(protocol: Protocol) -> Self {
        Self {
            protocol,
            decoder: SseBuffer::new(),
            usage: Usage::default(),
            content: false,
            finished: false,
            tool: false,
        }
    }

    /// A complete non-streaming answer must contain the corresponding shape.
    pub fn document(&mut self, v: &Value) -> Result<(), Fault> {
        self.inspect(v)?;
        let ok = match self.protocol {
            Protocol::Chat => v
                .pointer("/choices/0/message")
                .is_some_and(Value::is_object),
            Protocol::Messages => v["content"].is_array(),
            Protocol::Responses => {
                v["output"].is_array()
                    && (v["status"] == "completed" || v["status"] == "incomplete")
            }
        };
        if !ok {
            return Err(Fault::Invalid);
        }
        self.content = true;
        self.finished = true;
        Ok(())
    }

    pub fn push(&mut self, bytes: &[u8]) -> Result<(), Fault> {
        self.decoder
            .try_push_bytes(bytes)
            .map_err(|_| Fault::Invalid)?;
        while let Some(event) = self.decoder.next_block() {
            let data = split_sse_lines(event)
                .into_iter()
                .filter_map(|l| strip_sse_field(l, "data"))
                .collect::<Vec<_>>()
                .join("\n");
            if data.trim().is_empty() {
                continue;
            }
            if data.trim() == "[DONE]" {
                if self.protocol != Protocol::Chat || !self.content {
                    return Err(Fault::Invalid);
                }
                self.finished = true;
                continue;
            }
            let v: Value = serde_json::from_str(&data).map_err(|_| Fault::Invalid)?;
            self.inspect(&v)?;
        }
        Ok(())
    }
    pub fn eof(&self) -> Result<(), Fault> {
        if self.finished && self.content && self.decoder.pending().trim().is_empty() {
            Ok(())
        } else {
            Err(Fault::Invalid)
        }
    }

    fn inspect(&mut self, v: &Value) -> Result<(), Fault> {
        let event = v["type"].as_str().unwrap_or("");
        let response = if v["response"].is_object() {
            &v["response"]
        } else {
            v
        };
        if !v.is_object()
            || !v["error"].is_null()
            || !response["error"].is_null()
            || matches!(event, "error" | "response.failed" | "response.cancelled")
            || matches!(response["status"].as_str(), Some("failed" | "cancelled"))
        {
            let e = if v["error"].is_object() {
                &v["error"]
            } else {
                &response["error"]
            };
            return Err(match e["code"].as_str().or(e["type"].as_str()) {
                Some(
                    "rate_limit_exceeded"
                    | "overloaded_error"
                    | "server_error"
                    | "rate_limit_error",
                ) => Fault::Temporary,
                _ => Fault::Refused,
            });
        }
        self.usage.observe(response);
        self.usage.observe(&v["message"]);
        let nonempty = |v: &Value| v.as_str().is_some_and(|s| !s.is_empty());
        match self.protocol {
            Protocol::Chat => {
                let choice = &v["choices"][0];
                let d = &choice["delta"];
                if choice["finish_reason"] == "content_filter" || nonempty(&d["refusal"]) {
                    return Err(Fault::Refused);
                }
                self.tool |= d["tool_calls"].as_array().is_some_and(|a| !a.is_empty())
                    || d["function_call"].is_object();
                self.content |= self.tool
                    || ["content", "reasoning", "reasoning_content"]
                        .iter()
                        .any(|&k| nonempty(&d[k]))
                    || d["content"]
                        .as_array()
                        .is_some_and(|a| a.iter().any(|p| nonempty(&p["text"])));
                self.finished |= choice["finish_reason"].is_string();
            }
            Protocol::Messages => {
                let block = &v["content_block"];
                self.tool |= event == "content_block_start"
                    && matches!(block["type"].as_str(), Some("tool_use" | "server_tool_use"));
                self.content |= self.tool
                    || nonempty(&block["text"])
                    || nonempty(&block["thinking"])
                    || ["text", "thinking", "partial_json"]
                        .iter()
                        .any(|&k| nonempty(&v["delta"][k]));
                self.finished |= event == "message_stop";
                if v["delta"]["stop_reason"] == "refusal" {
                    return Err(Fault::Refused);
                }
            }
            Protocol::Responses => {
                self.tool |= event == "response.output_item.added"
                    && v["item"]["type"]
                        .as_str()
                        .is_some_and(|s| s.ends_with("_call"));
                self.content |= self.tool || (event.ends_with(".delta") && nonempty(&v["delta"]));
                if matches!(event, "response.completed" | "response.incomplete") {
                    self.finished = true;
                    self.content |= response["output"].as_array().is_some_and(|a| !a.is_empty());
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prelude_and_fragmented_text() {
        for (p, start, text, stop) in [
            (
                Protocol::Chat,
                r#"{"choices":[{"delta":{"role":"assistant"}}]}"#,
                r#"{"choices":[{"delta":{"content":"你"}}]}"#,
                "[DONE]",
            ),
            (
                Protocol::Responses,
                r#"{"type":"response.created"}"#,
                r#"{"type":"response.output_text.delta","delta":"你"}"#,
                r#"{"type":"response.completed"}"#,
            ),
            (
                Protocol::Messages,
                r#"{"type":"message_start"}"#,
                r#"{"type":"content_block_delta","delta":{"text":"你"}}"#,
                r#"{"type":"message_stop"}"#,
            ),
        ] {
            let mut inspect = Inspector::new(p);
            inspect
                .push(format!(":ping\r\n\r\ndata: {start}\r\n\r\n").as_bytes())
                .unwrap();
            assert!(!inspect.content);
            for byte in format!("data: {text}\n\n").bytes() {
                inspect.push(&[byte]).unwrap();
            }
            assert!(inspect.content);
            assert_eq!(inspect.eof(), Err(Fault::Invalid));
            inspect
                .push(format!("data: {stop}\n\n").as_bytes())
                .unwrap();
            inspect.eof().unwrap();
        }
    }
    #[test]
    fn incomplete_events_and_refusals_never_look_successful() {
        let mut i = Inspector::new(Protocol::Chat);
        assert_eq!(i.push(b"data: [DONE]\n\n"), Err(Fault::Invalid));
        assert_eq!(
            i.push(b"data: {\"error\":{\"code\":\"denied\"}}\n\n"),
            Err(Fault::Refused)
        );
        assert_eq!(
            i.push(b"data: {\"error\":{\"type\":\"overloaded_error\"}}\n\n"),
            Err(Fault::Temporary)
        );
        assert!(!i.content);
    }
    #[test]
    fn tool_start_commits_before_arguments() {
        let mut i = Inspector::new(Protocol::Messages);
        i.push(b"data: {\"type\":\"content_block_start\",\"content_block\":{\"type\":\"tool_use\"}}\n\n").unwrap();
        assert!(i.content && i.tool);
    }
}
