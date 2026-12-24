//! Execution evidence, paired only by unambiguous provider tool IDs.
use muster_i18n::{k, t};
use muster_proto::{app::TraceSpan, v1::AgentMessage};
use std::collections::HashMap;

pub fn spans(messages: &[AgentMessage], own: &str) -> Vec<TraceSpan> {
    let mut spans: Vec<TraceSpan> = Vec::new();
    let mut counts = HashMap::new();
    let mut pending = HashMap::new();
    // How the current turn ended, when its record says it did not complete.
    let mut outcome = None;
    for m in messages
        .iter()
        .filter(|m| m.kind == "tool_call" && !m.tool_call_id.is_empty())
    {
        *counts.entry(m.tool_call_id.as_str()).or_insert(0usize) += 1;
    }
    for m in messages {
        let status = match m.tool_status.as_str() {
            "completed" | "failed" | "interrupted" => m.tool_status.as_str(),
            "running" if matches!(own, "running" | "waiting_approval") => "running",
            _ => "unknown",
        };
        if m.kind == "tool_result"
            && !m.tool_call_id.is_empty()
            && let Some(index) = pending.remove(m.tool_call_id.as_str())
        {
            let span: &mut TraceSpan = &mut spans[index];
            span.status = status.into();
            span.ended_unix = m.ts_unix;
            span.duration_known = span.started_unix > 0 && m.ts_unix >= span.started_unix;
            span.duration_seconds = if span.duration_known {
                m.ts_unix - span.started_unix
            } else {
                0
            };
            span.detail
                .push_str(&format!("\n\n{}\n", t!(trace::OUTPUT)));
            span.detail.extend(m.text.chars().take(2000));
            continue;
        }
        if m.kind == "turn_status" && matches!(status, "failed" | "interrupted") {
            outcome = Some(status);
        } else if m.role == "user" && m.kind == "text" {
            outcome = None;
        }
        let opens_turn = m.role == "user" && m.kind == "text" && m.phase != "reasoning";
        let (kind, title) = match m.kind.as_str() {
            "tool_call" => ("tool", muster_i18n::text(k::timeline::TOOL)),
            "tool_result" => ("tool", muster_i18n::text(k::trace::UNPAIRED_TOOL_OUTPUT)),
            "turn_summary" => (
                "turn",
                match outcome {
                    Some("failed") => muster_i18n::text(k::trace::TURN_FAILED),
                    Some(_) => muster_i18n::text(k::trace::TURN_INTERRUPTED),
                    None => muster_i18n::text(k::trace::TURN_COMPLETED),
                },
            ),
            "turn_status" => ("status", muster_i18n::text(k::trace::TURN_STATUS)),
            _ if m.phase == "reasoning" => ("reasoning", muster_i18n::text(k::timeline::REASONING)),
            _ if opens_turn => ("turn", muster_i18n::text(k::trace::USER_MESSAGE)),
            _ => continue,
        };
        if m.kind == "tool_call"
            && !m.tool_call_id.is_empty()
            && counts.get(m.tool_call_id.as_str()) == Some(&1)
        {
            pending.insert(m.tool_call_id.as_str(), spans.len());
        }
        spans.push(TraceSpan {
            id: m.id.clone(),
            kind: kind.into(),
            title: if m.kind == "tool_call" {
                crate::timeline::tool_title(m)
            } else if kind == "reasoning" && !m.text.trim().is_empty() {
                crate::timeline::compact_label(&m.text)
            } else {
                title.into()
            },
            detail: if m.kind == "turn_summary" {
                m.usage
                    .as_ref()
                    .map(|u| {
                        t!(
                            trace::USAGE,
                            model = u.model,
                            input = u.input_tokens,
                            output = u.output_tokens
                        )
                    })
                    .unwrap_or_default()
            } else {
                m.text.chars().take(2000).collect()
            },
            status: if m.kind == "turn_summary" {
                outcome.take().unwrap_or("completed").into()
            } else {
                status.into()
            },
            started_unix: m.ts_unix,
            user_message: opens_turn,
            ..Default::default()
        });
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tool(id: &str, kind: &str, call: &str, ts: u64, status: &str) -> AgentMessage {
        AgentMessage {
            id: id.into(),
            kind: kind.into(),
            tool_call_id: call.into(),
            ts_unix: ts,
            tool_status: status.into(),
            ..Default::default()
        }
    }
    /// A turn opens with the person's message: shells find it by the flag,
    /// and its title is catalog text (archived ADR 0412 slice 3b).
    #[test]
    fn the_message_that_opens_a_turn_is_flagged_not_named() {
        let ask = AgentMessage {
            id: "ask".into(),
            role: "user".into(),
            kind: "text".into(),
            text: "run the tests".into(),
            ..Default::default()
        };
        let mut thought = ask.clone();
        thought.id = "thought".into();
        thought.phase = "reasoning".into();
        let spans = spans(&[ask, thought], "idle");
        assert_eq!(spans.len(), 2);
        assert!(spans[0].user_message);
        assert_eq!(spans[0].kind, "turn");
        assert_eq!(spans[0].title, muster_i18n::text(k::trace::USER_MESSAGE));
        assert!(!spans[1].user_message);
    }

    #[test]
    fn a_turn_that_did_not_complete_keeps_its_outcome() {
        let mut end = tool("end", "turn_status", "", 20, "failed");
        end.role = "system".into();
        let m = vec![
            tool("a", "tool_call", "a", 10, ""),
            tool("r", "tool_result", "a", 12, "failed"),
            end,
            tool("sum", "turn_summary", "", 21, ""),
            tool("sum2", "turn_summary", "", 30, ""),
        ];
        let s = spans(&m, "idle");
        let view: Vec<_> = s
            .iter()
            .map(|s| (s.kind.as_str(), s.title.as_str(), s.status.as_str()))
            .collect();
        assert_eq!(
            view,
            [
                ("tool", muster_i18n::text(k::timeline::TOOL), "failed"),
                ("status", muster_i18n::text(k::trace::TURN_STATUS), "failed"),
                ("turn", muster_i18n::text(k::trace::TURN_FAILED), "failed"),
                (
                    "turn",
                    muster_i18n::text(k::trace::TURN_COMPLETED),
                    "completed"
                )
            ]
        );
    }
    #[test]
    fn parallel_calls_pair_by_id_and_keep_unknown_or_reversed_times_unknown() {
        let m = vec![
            tool("a", "tool_call", "a", 10, "running"),
            tool("b", "tool_call", "b", 11, "running"),
            tool("r-b", "tool_result", "b", 15, "failed"),
            tool("r-a", "tool_result", "a", 13, "completed"),
        ];
        let s = spans(&m, "idle");
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].duration_seconds, 3);
        assert_eq!(s[1].duration_seconds, 4);
        assert_eq!(s[1].status, "failed");
        let m = vec![
            tool("a", "tool_call", "same", 10, "running"),
            tool("b", "tool_call", "same", 11, "running"),
            tool("r", "tool_result", "same", 15, "completed"),
        ];
        assert_eq!(spans(&m, "idle").len(), 3);
        for (start, end) in [(0, 2), (10, 9)] {
            let s = spans(
                &[
                    tool("a", "tool_call", "a", start, "running"),
                    tool("r", "tool_result", "a", end, "completed"),
                ],
                "idle",
            );
            assert!(!s[0].duration_known);
        }
        assert_eq!(
            spans(&[tool("a", "tool_call", "a", 10, "running")], "idle")[0].status,
            "unknown"
        );
    }
}
