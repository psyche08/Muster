//! Confirm sends from newly appended provider records of matching text (user
//! records, or a Claude prompt-queue acceptance/delivery), never from AX clicks.
//! Codex equal-label URL wrappers are formatting; other edits are not equivalent.
//! Turn-end records are diagnostic only: they cannot prove a prompt was lost.
use crate::{
    model::{Provider, now_unix, parse_ts},
    transcript::Tail,
    viewer::Discovered,
};
use serde_json::Value;
use std::path::Path;

pub type Source = std::sync::Arc<dyn Fn(&str) -> Result<Receipt, crate::Error> + Send + Sync>;

mod checkpoint;
pub struct Receipt(Inner, Option<Box<checkpoint::Live>>);

pub(crate) use checkpoint::verify as verify_checkpoint;

enum Inner {
    Transcript {
        tail: Tail,
        provider: Provider,
        text: String,
        invalidated: bool,
        /// Provider time (Unix seconds) of the first turn end appended after
        /// the press without the text before it.
        turn_ended: Option<u64>,
    },
    /// A paginated thread without a verifiable rollout may still produce queue evidence.
    NoRollout,
}

impl Receipt {
    pub fn new(path: &Path, provider: Provider, text: &str) -> std::io::Result<Self> {
        Ok(Self(
            Inner::Transcript {
                tail: Tail::from_end(path)?,
                provider,
                text: text.trim_end().into(),
                invalidated: false,
                turn_ended: None,
            },
            None,
        ))
    }
    /// The receipt for a discovered session, from whatever its provider keeps.
    pub fn for_session(session: &Discovered, text: &str) -> std::io::Result<Self> {
        if let Some(own) = session.provider.driver().receipt(session, text) {
            return own;
        }
        let mut receipt = if crate::codex_history::is(session) {
            match crate::codex_history::receipt_rollout(session) {
                Some(path) => Self::new(&path, session.provider, text)?,
                None => Self(Inner::NoRollout, None),
            }
        } else {
            Self::new(&session.path, session.provider, text)?
        };
        let tail = match &receipt.0 {
            Inner::Transcript { tail, .. } => Some(tail),
            Inner::NoRollout => None,
        };
        receipt.1 = checkpoint::Live::capture(session, text, tail).map(Box::new);
        Ok(receipt)
    }
    /// Only the final candidate for a submit may persist its read position.
    pub fn checkpoint(&self) -> Result<(), crate::Error> {
        if let Some(live) = &self.1
            && let Some(delivery) = crate::control_guard::current_delivery()
        {
            delivery.checkpoint(&live.text, &live.encode()?)?;
        }
        Ok(())
    }
    /// The transcript was rewritten after the press: its offsets, and so any
    /// "newly appended" record, can no longer be trusted.
    pub fn invalidated(&self) -> bool {
        match &self.0 {
            Inner::Transcript { invalidated, .. } => *invalidated,
            Inner::NoRollout => false,
        }
    }
    /// When a turn first ended after the press with the text still absent
    /// (provider time, Unix seconds). `None` until then, after a rewrite, and
    /// for a receipt that tails no transcript.
    pub fn turn_ended(&self) -> Option<u64> {
        match &self.0 {
            Inner::Transcript {
                invalidated: false,
                turn_ended,
                ..
            } => *turn_ended,
            _ => None,
        }
    }
    pub fn confirmed(&mut self) -> bool {
        self.appended() || self.1.as_mut().is_some_and(|c| c.confirmed())
    }

    fn appended(&mut self) -> bool {
        let (tail, provider, text, invalidated, turn_ended) = match &mut self.0 {
            Inner::Transcript {
                tail,
                provider,
                text,
                invalidated,
                turn_ended,
            } => (tail, *provider, text, invalidated, turn_ended),
            Inner::NoRollout => return false,
        };
        let Ok(read) = tail.read() else {
            return false;
        };
        *invalidated |= read.truncated;
        if *invalidated {
            return false;
        }
        for (_, record) in &read.records {
            if user_text(record, provider).is_some_and(|t| text_matches(provider, text, &t)) {
                return true;
            }
            if turn_ended.is_none() && ends_turn(record, provider) {
                *turn_ended = Some(
                    record["timestamp"]
                        .as_str()
                        .map(parse_ts)
                        .filter(|&t| t > 0)
                        .unwrap_or_else(now_unix),
                );
            }
        }
        false
    }
}

/// Recognize Codex's observed URL wrapping and full multiline composer serialization.
/// Normalize the observed side only: literal Markdown in a prompt stays literal.
pub fn text_matches(provider: Provider, submitted: &str, observed: &str) -> bool {
    let submitted = submitted.trim_end();
    let observed = observed.trim_end();
    if submitted == observed {
        return true;
    }
    provider
        .jsonl()
        .is_some_and(|(_, hooks)| hooks.rewritten_prompt(submitted, observed))
}

pub(crate) fn unwrap_url_links(text: &str) -> String {
    use std::sync::LazyLock;
    // Be conservative with literal code; this is not Markdown interpretation.
    if text.contains('`') {
        return text.to_owned();
    }
    static LINKS: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"\[(https?://[^\s\[\]\(\)\\`]+)\]\((https?://[^\s\[\]\(\)\\`]+)\)")
            .unwrap()
    });
    LINKS
        .replace_all(text, |caps: &regex::Captures<'_>| {
            let whole = caps.get(0).unwrap();
            let before = &text[..whole.start()];
            if caps[1] == caps[2] && !before.ends_with(['!', '\\']) {
                caps[1].to_owned()
            } else {
                whole.as_str().to_owned()
            }
        })
        .into_owned()
}

/// The provider finished a turn (the grammar's `turn.ended`: a main-thread
/// Claude reply that ended it, Codex's task completion or abort). Any prompt
/// it held for the turn was handed over by then.
fn ends_turn(record: &Value, provider: Provider) -> bool {
    provider
        .jsonl()
        .is_some_and(|(records, _)| crate::jsonl::ends_turn(records, record))
}

/// The exact text of a user message (the grammar's message rule), or of a
/// prompt the app queued (the source's hook). A message answering tools is
/// not a prompt.
fn user_text(record: &Value, provider: Provider) -> Option<String> {
    use crate::profile::field;
    if provider == crate::claude::PROVIDER && record["turnOrigin"] == "peer" {
        return None;
    }
    let (records, hooks) = provider.jsonl()?;
    if let Some(text) = hooks.queued_text(record) {
        return Some(text);
    }
    let message = crate::jsonl::message(records, record)?;
    if field(message, records.message.role) != "user" {
        return None;
    }
    let content = field(message, records.message.content);
    let text = match content.as_str() {
        Some(text) => text.to_owned(),
        None => block_prompt(content, records, record, hooks)?,
    };
    if let Some(typed) = hooks.typed_text(&text) {
        return Some(typed);
    }
    Some(text)
}

/// The prompt in a content block list; `None` when it answers tools.
fn block_prompt(
    content: &Value,
    records: &crate::profile::Records,
    record: &Value,
    hooks: &dyn crate::jsonl::Hooks,
) -> Option<String> {
    use crate::profile::Where;
    let parts = content.as_array()?;
    if let Where::Block(result) = records.tool_result.at
        && parts.iter().any(|p| p["type"] == result)
    {
        return None;
    }
    let texts = crate::jsonl::block_texts(content, records.message.text_blocks);
    let skipped = hooks.prompt_preamble(record, &texts);
    Some(texts[skipped..].join("\n"))
}

/// Claude records a slash command it ran as tags, not as the typed text:
/// `<command-name>/compact</command-name>` with its message and arguments
/// (written once the command finishes). Only a record made of nothing but
/// those tags stands for the typed `/name args`.
pub(crate) fn slash_command(text: &str) -> Option<String> {
    let mut rest = text.trim();
    let (mut name, mut args) = (None, "");
    while !rest.is_empty() {
        let inner = rest.strip_prefix('<')?;
        let end = inner.find('>')?;
        let tag = &inner[..end];
        let after = &inner[end + 1..];
        let close = format!("</{tag}>");
        let stop = after.find(close.as_str())?;
        let body = after[..stop].trim();
        match tag {
            "command-name" => name = Some(body),
            "command-args" => args = body,
            "command-message" => {}
            _ => return None,
        }
        rest = after[stop + close.len()..].trim_start();
    }
    let name = name.filter(|n| n.starts_with('/') && n.len() > 1)?;
    Some(if args.is_empty() {
        name.to_owned()
    } else {
        format!("{name} {args}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn paginated_receipt_follows_only_new_records_in_the_registered_session() {
        let dir = tempfile::tempdir().unwrap();
        let id = "11111111-1111-4111-8111-111111111111";
        let session = Discovered {
            id: id.into(),
            provider: crate::codex::PROVIDER,
            path: dir.path().join("thread_history_1.sqlite"),
            modified: std::time::SystemTime::UNIX_EPOCH,
            size: 0,
            archived: false,
            hidden: false,
            parent_id: None,
            relation: "",
            meta: Default::default(),
            custom_title: false,
            entrypoint: Some("paginated".into()),
            launch: "",
            muster_archivable: false,
        };
        let state = rusqlite::Connection::open(dir.path().join("state_5.sqlite")).unwrap();
        state
            .execute_batch("CREATE TABLE threads(id TEXT PRIMARY KEY,rollout_path TEXT)")
            .unwrap();
        let make = |file: &str, session_id: &str| {
            let mut f = std::fs::File::create(dir.path().join(file)).unwrap();
            writeln!(
                f,
                "{}",
                serde_json::json!({"type":"session_meta","payload":{"id":session_id}})
            )
            .unwrap();
            f
        };
        let mut own = make("own.jsonl", id);
        let mut other = make("other.jsonl", "22222222-2222-4222-8222-222222222222");
        state
            .execute("INSERT INTO threads VALUES(?1,'other.jsonl')", [id])
            .unwrap();
        let prompt = "First line\n第二行";
        let record = serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"First line\\\n第二行"}]}});
        let mut wrong = Receipt::for_session(&session, prompt).unwrap();
        writeln!(other, "{record}").unwrap();
        assert!(!wrong.confirmed());
        state
            .execute(
                "UPDATE threads SET rollout_path='own.jsonl' WHERE id=?1",
                [id],
            )
            .unwrap();
        writeln!(own, "{record}").unwrap();
        let mut receipt = Receipt::for_session(&session, prompt).unwrap();
        writeln!(other, "{record}").unwrap();
        assert!(!receipt.confirmed());
        write!(own, "{record}").unwrap();
        assert!(!receipt.confirmed());
        writeln!(own).unwrap();
        assert!(receipt.confirmed());
    }

    #[test]
    fn codex_equal_url_formatting_is_not_general_markdown_equivalence() {
        let prompt = "read https://example.com/article?a=1 then http://example.org/x ";
        let formatted = "read [https://example.com/article?a=1](https://example.com/article?a=1) then [http://example.org/x](http://example.org/x)\n";
        assert!(text_matches(crate::codex::PROVIDER, prompt, formatted));
        assert!(!text_matches(crate::claude::PROVIDER, prompt, formatted));
        for changed in [
            "read [https://example.com/article?a=1](https://example.com/other) then http://example.org/x",
            "read [article](https://example.com/article?a=1) then http://example.org/x",
            "read ![https://example.com/article?a=1](https://example.com/article?a=1) then http://example.org/x",
            "Read https://example.com/article?a=1 then http://example.org/x",
        ] {
            assert!(!text_matches(crate::codex::PROVIDER, prompt, changed));
        }
        assert!(!text_matches(
            crate::codex::PROVIDER,
            "`https://example.com`",
            "`[https://example.com](https://example.com)`"
        ));
        assert!(
            !text_matches(crate::codex::PROVIDER, formatted, prompt),
            "do not strip user-authored literal Markdown"
        );
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let record = serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":formatted}]}});
        writeln!(file, "{record}").unwrap();
        let mut receipt = Receipt::new(file.path(), crate::codex::PROVIDER, prompt).unwrap();
        assert!(
            !receipt.confirmed(),
            "an older equal message is not this send"
        );
        let mut assistant = record.clone();
        assistant["payload"]["role"] = "assistant".into();
        writeln!(file, "{assistant}").unwrap();
        assert!(!receipt.confirmed());
        write!(file, "{record}").unwrap();
        assert!(!receipt.confirmed());
        writeln!(file).unwrap();
        assert!(receipt.confirmed());
    }

    #[test]
    fn claude_desktop_human_receipt_with_separate_notification_blocks() {
        let human = serde_json::json!({
            "type": "user", "origin": {"kind": "human"}, "turnOrigin": "human",
            "entrypoint": "claude-desktop",
            "message": {"role": "user", "content": [
                {"type": "text", "text": "<system-reminder>\nA linked session finished.\n</system-reminder>\n"},
                {"type": "text", "text": "<system-reminder>\nLinked sessions now.\n</system-reminder>\n\n"},
                {"type": "text", "text": "send me"}
            ]}
        });
        assert_eq!(
            user_text(&human, crate::claude::PROVIDER).as_deref(),
            Some("send me")
        );
        let mut automatic = human.clone();
        automatic["origin"]["kind"] = "automatic".into();
        assert_ne!(
            user_text(&automatic, crate::claude::PROVIDER).as_deref(),
            Some("send me")
        );
        let mut quoted = human.clone();
        quoted["message"]["content"][0]["text"] = "Quoted notification: send me".into();
        assert_ne!(
            user_text(&quoted, crate::claude::PROVIDER).as_deref(),
            Some("send me")
        );
        let mut tool = human.clone();
        tool["message"]["content"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({"type": "tool_result", "content": "send me"}));
        assert_eq!(user_text(&tool, crate::claude::PROVIDER), None);
        let mut embedded = human.clone();
        embedded["message"]["content"] = serde_json::json!([
            {"type":"text","text":"<system-reminder>\nnotification\n</system-reminder>\n\nsend me"}
        ]);
        assert_ne!(
            user_text(&embedded, crate::claude::PROVIDER).as_deref(),
            Some("send me")
        );

        let mut file = tempfile::NamedTempFile::new().unwrap();
        let mut receipt = Receipt::new(file.path(), crate::claude::PROVIDER, "send me").unwrap();
        writeln!(file, "{human}").unwrap();
        assert!(receipt.confirmed());
    }
    #[test]
    fn codex_rollout_confirms_the_actual_translated_prompt_only() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let event = |kind: &str, text: &str| {
            serde_json::json!({
                "type":"event_msg","payload":{"type":kind, "message":text}
            })
        };
        let english = "Check the module";
        writeln!(file, "{}", event("user_message", english)).unwrap();
        let mut receipt = Receipt::new(file.path(), crate::codex::PROVIDER, english).unwrap();
        for (kind, text) in [
            ("user_message", "检查模块"),
            ("agent_message", english),
            ("user_message", "Check the module again"),
        ] {
            writeln!(file, "{}", event(kind, text)).unwrap();
            assert!(!receipt.confirmed());
        }
        writeln!(file, "{}", event("user_message", english)).unwrap();
        assert!(receipt.confirmed());
    }
    #[test]
    fn receipt_requires_a_new_complete_user_record() {
        for provider in [crate::claude::PROVIDER, crate::codex::PROVIDER] {
            let mut file = tempfile::NamedTempFile::new().unwrap();
            let record = if provider == crate::claude::PROVIDER {
                serde_json::json!({"type":"user","message":{"role":"user","content":"send me"}})
            } else {
                serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"send me"}]}})
            };
            writeln!(file, "{record}").unwrap();
            let mut receipt = Receipt::new(file.path(), provider, "send me").unwrap();
            assert!(
                !receipt.confirmed(),
                "old matching messages are not acknowledgements"
            );
            write!(file, "{record}").unwrap();
            assert!(
                !receipt.confirmed(),
                "partial JSONL is not an acknowledgement"
            );
            writeln!(file).unwrap();
            assert!(receipt.confirmed());
        }
    }
    #[test]
    fn claude_prompts_submitted_during_a_running_turn_confirm_the_send() {
        // Sanitized from Mac-B session example-session, 2026-10-02 18:57 CST: the
        // press was accepted into Claude's prompt queue and absorbed into the
        // running turn, but no `user` record was written for 46 minutes.
        let enqueue = serde_json::json!({"type":"queue-operation","operation":"enqueue","timestamp":"2026-10-02T10:57:01.167Z","sessionId":"s","content":"send me"});
        let absorbed = serde_json::json!({"type":"attachment","isSidechain":false,"attachment":{"type":"queued_command","commandMode":"prompt","origin":{"kind":"human"},"prompt":"send me"}});
        let blocks = serde_json::json!({"type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","prompt":[{"type":"text","text":"send me"}]}});
        for evidence in [&enqueue, &absorbed, &blocks] {
            let mut file = tempfile::NamedTempFile::new().unwrap();
            // An identical earlier submission is never an acknowledgement.
            writeln!(file, "{evidence}").unwrap();
            let mut receipt =
                Receipt::new(file.path(), crate::claude::PROVIDER, "send me").unwrap();
            assert!(!receipt.confirmed());
            writeln!(file, "{evidence}").unwrap();
            assert!(receipt.confirmed(), "{evidence}");
            // Codex transcripts never carry Claude queue records.
            assert!(user_text(evidence, crate::codex::PROVIDER).is_none());
        }
        for other in [
            serde_json::json!({"type":"queue-operation","operation":"remove","reason":"absorbed_mid_turn","content":"send me"}),
            serde_json::json!({"type":"queue-operation","operation":"dequeue"}),
            serde_json::json!({"type":"attachment","attachment":{"type":"queued_command","commandMode":"task-notification","prompt":"send me"}}),
            serde_json::json!({"type":"attachment","attachment":{"type":"queued_command","commandMode":"prompt","origin":{"kind":"peer"},"prompt":"send me"}}),
            serde_json::json!({"type":"attachment","isSidechain":true,"attachment":{"type":"queued_command","commandMode":"prompt","prompt":"send me"}}),
            serde_json::json!({"type":"attachment","attachment":{"type":"file","prompt":"send me"}}),
        ] {
            assert!(
                user_text(&other, crate::claude::PROVIDER).is_none(),
                "{other}"
            );
        }
    }
    #[test]
    fn a_turn_that_ends_without_the_text_is_recorded() {
        // Sanitized from Mac-B session example-session, 2026-10-04 03:39:14Z: the
        // press landed during a running turn, but Claude Code never queued
        // the prompt; the turn ended at 03:40:28Z and nothing followed.
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let mut receipt = Receipt::new(file.path(), crate::claude::PROVIDER, "send me").unwrap();
        for record in [
            serde_json::json!({"type":"assistant","timestamp":"2026-10-04T03:39:20Z","message":{"role":"assistant","stop_reason":"tool_use","content":[]}}),
            serde_json::json!({"type":"assistant","isSidechain":true,"timestamp":"2026-10-04T03:39:30Z","message":{"role":"assistant","stop_reason":"end_turn","content":[]}}),
        ] {
            writeln!(file, "{record}").unwrap();
        }
        assert!(!receipt.confirmed());
        assert_eq!(
            receipt.turn_ended(),
            None,
            "tool calls and sidechains go on"
        );
        writeln!(file, "{}", serde_json::json!({"type":"assistant","timestamp":"2026-10-04T03:40:28Z","message":{"role":"assistant","stop_reason":"end_turn","content":[]}})).unwrap();
        writeln!(file, "{}", serde_json::json!({"type":"assistant","timestamp":"2026-10-04T03:50:00Z","message":{"role":"assistant","stop_reason":"end_turn","content":[]}})).unwrap();
        assert!(!receipt.confirmed());
        assert_eq!(
            receipt.turn_ended(),
            Some(1_791_085_228),
            "the first end counts"
        );
        // A late receipt still confirms.
        writeln!(
            file,
            "{}",
            serde_json::json!({"type":"user","message":{"role":"user","content":"send me"}})
        )
        .unwrap();
        assert!(receipt.confirmed());

        let mut file = tempfile::NamedTempFile::new().unwrap();
        let mut receipt = Receipt::new(file.path(), crate::codex::PROVIDER, "send me").unwrap();
        writeln!(file, "{}", serde_json::json!({"type":"event_msg","timestamp":"2026-10-04T03:40:28Z","payload":{"type":"task_complete"}})).unwrap();
        assert!(!receipt.confirmed());
        assert_eq!(receipt.turn_ended(), Some(1_791_085_228));
        // A rewritten transcript proves nothing, not even the turn end.
        file.as_file().set_len(0).unwrap();
        assert!(!receipt.confirmed());
        assert_eq!(receipt.turn_ended(), None);
    }

    #[test]
    fn tool_results_and_sidechains_cannot_confirm_a_send() {
        for record in [
            serde_json::json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"send me"}]}}),
            serde_json::json!({"type":"user","isSidechain":true,"message":{"role":"user","content":"send me"}}),
            serde_json::json!({"type":"assistant","message":{"role":"assistant","content":"send me"}}),
        ] {
            assert!(user_text(&record, crate::claude::PROVIDER).is_none());
        }
    }

    #[test]
    fn a_claude_slash_command_record_confirms_the_typed_command() {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        let mut receipt = Receipt::new(file.path(), crate::claude::PROVIDER, "/compact").unwrap();
        // Claude Desktop writes the compaction first, the command record last.
        for record in [
            serde_json::json!({"type":"system","subtype":"compact_boundary","content":"Conversation compacted"}),
            serde_json::json!({"type":"user","isCompactSummary":true,"message":{"role":"user","content":"This session is being continued."}}),
            serde_json::json!({"type":"user","isMeta":true,"message":{"role":"user","content":"<local-command-caveat>Caveat.</local-command-caveat>"}}),
        ] {
            writeln!(file, "{record}").unwrap();
        }
        assert!(!receipt.confirmed());
        writeln!(file, "{}", serde_json::json!({"type":"user","message":{"role":"user","content":"<command-name>/compact</command-name>\n            <command-message>compact</command-message>\n            <command-args></command-args>"}})).unwrap();
        assert!(receipt.confirmed());

        let record = |content: &str| serde_json::json!({"type":"user","message":{"role":"user","content":content}});
        let typed = |content: &str| user_text(&record(content), crate::claude::PROVIDER);
        assert_eq!(
            typed("<command-message>review</command-message>\n<command-name>/review</command-name>\n<command-args>42</command-args>").as_deref(),
            Some("/review 42")
        );
        // Output, other tags or extra text are not the typed command.
        assert_eq!(
            typed("<local-command-stdout>Compacted </local-command-stdout>").as_deref(),
            Some("<local-command-stdout>Compacted </local-command-stdout>")
        );
        assert_eq!(
            typed("<command-name>/compact</command-name> please").as_deref(),
            Some("<command-name>/compact</command-name> please")
        );
        assert_eq!(
            typed("<command-name>compact</command-name>").as_deref(),
            Some("<command-name>compact</command-name>")
        );
        // Codex records no such tags; its text stays literal.
        let codex = serde_json::json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"<command-name>/compact</command-name>"}]}});
        assert_eq!(
            user_text(&codex, crate::codex::PROVIDER).as_deref(),
            Some("<command-name>/compact</command-name>")
        );
    }
}
