//! Conversion between client protocols and a Chat Completions upstream.
mod inspect;
pub use inspect::{Fault, Inspector, Usage};
mod json_canonical;
mod providers;
mod reasoning;
mod sse;
mod thinking_optimizer;
mod tool_media;
pub use reasoning::CodexChatReasoningConfig;
mod error {
    #[derive(Debug, thiserror::Error)]
    pub enum ProxyError {
        #[error("{0}")]
        TransformError(String),
    }
}

use bytes::Bytes;
use futures_util::{Stream, StreamExt, stream::BoxStream};
use providers::{
    codex_responses_sse, streaming, streaming_codex_chat, transform, transform_codex_chat as codex,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protocol {
    Chat,
    Messages,
    Responses,
}

impl Protocol {
    pub fn path(self) -> &'static str {
        match self {
            Self::Chat => "/v1/chat/completions",
            Self::Messages => "/v1/messages",
            Self::Responses => "/v1/responses",
        }
    }
}

/// Keep client-specific tool metadata with the one attempt that produced it.
/// No provider state can be shared between concurrent requests.
pub struct Reply(Encoding);
enum Encoding {
    Native,
    Messages,
    Responses(Box<codex::CodexToolContext>),
}

#[derive(Debug, thiserror::Error)]
#[error("unsupported model protocol or malformed payload")]
pub struct Incompatible;

pub fn prepare(
    from: Protocol,
    to: Protocol,
    mut body: Value,
    model: &str,
    preserve_reasoning: bool,
) -> Result<(Value, Reply), Incompatible> {
    if !body.is_object() || model.is_empty() {
        return Err(Incompatible);
    }
    let original = body.get("model").and_then(Value::as_str).map(str::to_owned);
    body["model"] = model.into();
    if from == to {
        return Ok((body, Reply(Encoding::Native)));
    }
    if to != Protocol::Chat
        || body["input"].as_array().is_some_and(|items| {
            items
                .iter()
                .any(providers::codex_compaction::is_unrecognized_compaction_item)
        })
        || body
            .get("previous_response_id")
            .is_some_and(|v| !v.is_null())
    {
        return Err(Incompatible);
    }
    let tools = body
        .get("tools")
        .and_then(Value::as_array)
        .into_iter()
        .flatten();
    if tools.clone().any(|tool| match from {
        Protocol::Messages => {
            tool.get("name").and_then(Value::as_str).is_none()
                || !matches!(
                    tool.get("type").and_then(Value::as_str),
                    None | Some("custom")
                )
        }
        Protocol::Responses => !matches!(
            tool.get("type").and_then(Value::as_str),
            Some("function" | "custom" | "namespace" | "tool_search")
        ),
        Protocol::Chat => false,
    }) {
        return Err(Incompatible);
    }
    match from {
        Protocol::Messages => {
            transform::make_default_adaptive_thinking_explicit(&mut body, original.as_deref());
            let request =
                transform::anthropic_to_openai_with_reasoning_content(body, preserve_reasoning)
                    .map_err(|_| Incompatible)?;
            Ok((request, Reply(Encoding::Messages)))
        }
        Protocol::Responses => {
            let ctx = codex::build_codex_tool_context_from_request(&body);
            let request =
                codex::responses_to_chat_completions_with_reasoning(body, None, preserve_reasoning)
                    .map_err(|_| Incompatible)?;
            Ok((request, Reply(Encoding::Responses(Box::new(ctx)))))
        }
        _ => Err(Incompatible),
    }
}
impl Reply {
    pub fn value(self, body: Value) -> Result<Value, Incompatible> {
        match self.0 {
            Encoding::Native => Ok(body),
            Encoding::Messages => transform::openai_to_anthropic(body),
            Encoding::Responses(ctx) => codex::chat_completion_to_response_with_context(body, &ctx),
        }
        .map_err(|_| Incompatible)
    }
    pub fn events(
        self,
        source: impl Stream<Item = io::Result<Bytes>> + Send + 'static,
    ) -> BoxStream<'static, io::Result<Bytes>> {
        match self.0 {
            Encoding::Native => source.boxed(),
            Encoding::Messages => streaming::create_anthropic_sse_stream(source).boxed(),
            Encoding::Responses(ctx) => codex_responses_sse::stamp_sequence_numbers(
                streaming_codex_chat::create_responses_sse_stream_from_chat_with_context(
                    source, *ctx,
                ),
            )
            .boxed(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn state_and_provider_tools_cannot_be_silently_downgraded() {
        for input in [
            json!({"previous_response_id":"resp_fixture"}),
            json!({"input":[{"type":"compaction","encrypted_content":"opaque"}]}),
            json!({"tools":[{"type":"web_search"}]}),
        ] {
            assert!(
                prepare(
                    Protocol::Responses,
                    Protocol::Chat,
                    input.clone(),
                    "chat",
                    false
                )
                .is_err()
            );
            let (native, _) = prepare(
                Protocol::Responses,
                Protocol::Responses,
                input.clone(),
                "native",
                false,
            )
            .unwrap();
            for (k, v) in input.as_object().unwrap() {
                assert_eq!(native[k], *v);
            }
        }
    }

    #[test]
    fn directions_without_an_adapter_are_refused() {
        assert!(
            prepare(
                Protocol::Messages,
                Protocol::Responses,
                json!({}),
                "example",
                false
            )
            .is_err()
        );
        assert!(
            prepare(
                Protocol::Chat,
                Protocol::Messages,
                json!({}),
                "example",
                false
            )
            .is_err()
        );
    }
}
