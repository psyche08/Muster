//! The one reader of JSONL session sources (ARCHITECTURE §3.6.4, step 3).
//! Which records are messages, tool calls, tool results and turn boundaries,
//! and where their fields live, is the app's record grammar
//! (`profile::Records`, from `profiles/<app>.toml`); what the grammar cannot
//! say is a named [`Hooks`] implementation per source (how text is cleaned,
//! which records rename a session, turn usage, a prompt the app queued).
//! The engine turns appended records into [`Message`]s with the same ids,
//! kinds, texts and phases the per-source readers produced before it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::model::{Message, MessageKind, Provider, Role, SessionMeta, SessionState, parse_ts};
use crate::profile::{BlockIds, OtherRoles, Records, Where, field};
use crate::text::{clip, compact};
use crate::transcript::Tail;
use crate::viewer::{Discovered, Polled, Viewer};

/// What a source needs code for.
pub trait Hooks: Send + Sync {
    /// A text block as the reader should see it; blank means "not a message".
    fn text(&self, role: Role, raw: &str) -> String;
    /// A record that names the session: the title, and whether a person
    /// chose it (a given name is never replaced by a generated one).
    fn title(&self, _record: &Value) -> Option<(String, bool)> {
        None
    }
    /// Displayable reasoning summary in a standalone provider record.
    fn reasoning_summary(&self, _record: &Value) -> Option<String> {
        None
    }
    /// The turn summary a record completes, if any.
    fn usage(
        &self,
        tracker: &mut crate::usage::Tracker,
        offset: u64,
        record: &Value,
    ) -> Option<Message>;
    /// How the turn a record ends went, when it did not simply complete.
    fn outcome(&self, _offset: u64, _record: &Value) -> Option<Message> {
        None
    }
    /// The exact prompt a record carries outside a user message (a prompt
    /// the app queued for a running turn); confirms a send like a user
    /// message does.
    fn queued_text(&self, _record: &Value) -> Option<String> {
        None
    }
    /// Where the files a transcript refers to are kept, when its records
    /// name them instead of carrying them.
    fn attachment_home(&self, _transcript: &Path) -> Option<PathBuf> {
        None
    }
    /// Whether a transcript discovered as a child session shows the
    /// sidechain records a parent's transcript hides.
    fn child_sidechain(&self) -> bool {
        false
    }
    /// The bytes of an image block, for its preview.
    fn image(&self, _block: &Value, _attachment_home: Option<&Path>) -> Option<Vec<u8>> {
        None
    }
    /// Whether tool calls and their results may be the app's own cards
    /// (`claude_cards`).
    fn cards(&self) -> bool {
        false
    }
    /// `Some(true)` for a record that compacts the conversation,
    /// `Some(false)` for a conversation message, `None` for anything else
    /// (metadata, a command's own records).
    fn compaction(&self, _record: &Value) -> Option<bool> {
        None
    }
    /// A child transcript's record as the grammar should read it, when the
    /// app marks it in a way that would hide it.
    fn child_record(&self, _record: &Value) -> Option<Value> {
        None
    }
    /// The text a person typed, when the app records what it made of it
    /// instead (a command it ran).
    fn typed_text(&self, _text: &str) -> Option<String> {
        None
    }
    /// How many leading text blocks of a user record the app put before
    /// the person's prompt.
    fn prompt_preamble(&self, _record: &Value, _texts: &[String]) -> usize {
        0
    }
    /// Whether `observed` is `submitted` as the app rewrites a prompt
    /// when it records it; the two already differ.
    fn rewritten_prompt(&self, _submitted: &str, _observed: &str) -> bool {
        false
    }
    /// The questions the app is asking, read from the complete records in
    /// `bytes`, the end of a transcript.
    fn questions(&self, _bytes: &[u8], _session: &str) -> crate::questions::Snapshot {
        Default::default()
    }
    /// A content block the grammar names neither as text nor as media, as
    /// the system line that stands for it.
    fn other_block(&self, _kind: &str, _block: &Value) -> Option<String> {
        None
    }
    /// A prompt the app delivered into a running turn outside a user
    /// message, as the person's message reads. Unlike [`Hooks::queued_text`]
    /// it is only the delivery, never the app's acceptance of the prompt.
    fn delivered_prompt(&self, _record: &Value) -> Option<String> {
        None
    }
    /// A user text block that is not a prompt but the output of a command
    /// the person ran: the tool name it is shown under, and the output.
    fn command_output(&self, _raw: &str) -> Option<(&'static str, String)> {
        None
    }
    /// A record that is no message but that the reader should see as a
    /// notice line (an API error and its retry, a failed hook).
    fn notice(&self, _record: &Value) -> Option<String> {
        None
    }
}

/// The source's state directory: the environment override, else the
/// directory under `$HOME`.
pub fn home(records: &Records) -> Option<PathBuf> {
    if let Ok(dir) = std::env::var(records.home.env)
        && !dir.is_empty()
    {
        return Some(PathBuf::from(dir));
    }
    std::env::home_dir().map(|h| h.join(records.home.dir))
}

/// Whether a record is one the grammar says to ignore entirely.
pub fn skipped(records: &Records, record: &Value) -> bool {
    records.skip.iter().any(|m| m.matches(record))
}

/// The message envelope of a record, when the record is a message that is
/// not skipped.
pub fn message<'a>(records: &Records, record: &'a Value) -> Option<&'a Value> {
    (!skipped(records, record) && records.message.when.matches(record))
        .then(|| records.message.envelope(record))
}

/// The text of a content value's blocks of the given types, in order.
pub fn block_texts(content: &Value, types: &[&str]) -> Vec<String> {
    match content {
        Value::String(s) => vec![s.clone()],
        Value::Array(items) => items
            .iter()
            .filter(|b| b["type"].as_str().is_some_and(|t| types.contains(&t)))
            .filter_map(|b| b["text"].as_str().map(str::to_string))
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether the content carries anything a person would see: non-blank
/// text, or a block of one of the given types.
pub fn has_content(content: &Value, types: &[&str]) -> bool {
    content.as_str().is_some_and(|s| !s.trim().is_empty())
        || content.as_array().is_some_and(|blocks| {
            blocks
                .iter()
                .any(|b| b["type"].as_str().is_some_and(|t| types.contains(&t)))
        })
}

/// A tool result's text: the texts of its parts, else the value itself.
/// Parts that load tool definitions (`tool_reference`, a tool search's
/// result) name the tools they loaded.
pub(crate) fn output_text(value: &Value) -> String {
    match value {
        Value::Array(parts) => {
            let mut texts: Vec<String> = parts
                .iter()
                .filter_map(|p| p["text"].as_str().map(str::to_owned))
                .collect();
            let loaded: Vec<&str> = parts
                .iter()
                .filter(|p| p["type"] == "tool_reference")
                .filter_map(|p| p["tool_name"].as_str())
                .collect();
            if !loaded.is_empty() {
                texts.push(format!("Loaded tools: {}", loaded.join(", ")));
            }
            texts.join("\n")
        }
        other => compact(other),
    }
}

/// The first present of several fields.
fn first<'a>(value: &'a Value, paths: &[&str]) -> &'a Value {
    paths
        .iter()
        .map(|p| field(value, p))
        .find(|v| !v.is_null())
        .unwrap_or(&Value::Null)
}

/// A session's record timestamp, in Unix seconds (0 when absent): an
/// RFC 3339 string, or a number of milliseconds since the epoch.
pub fn timestamp(records: &Records, record: &Value) -> u64 {
    let value = field(record, records.timestamp);
    match value.as_str() {
        Some(text) => parse_ts(text),
        None => value.as_u64().map_or(0, |ms| ms / 1000),
    }
}

/// Whether the record ends a turn.
pub fn ends_turn(records: &Records, record: &Value) -> bool {
    !skipped(records, record) && records.turn.ends(record)
}

/// The engine over one session's records, wherever they come from: a
/// transcript file ([`JsonlViewer`]) or a cloud session's event stream
/// (`crate::cloud`). It keeps the turn state, the title and the tool names
/// between reads.
#[derive(Clone)]
pub struct Reader {
    provider: Provider,
    sidechain: bool,
    attachment_home: Option<PathBuf>,
    records: &'static Records,
    hooks: &'static dyn Hooks,
    usage: crate::usage::Tracker,
    meta: SessionMeta,
    state: SessionState,
    custom_title: bool,
    /// Records before the grammar's `bootstrap_until` are the app's own
    /// bootstrap and are never shown.
    bootstrap: bool,
    /// Tool call ids seen, to name their results.
    calls: HashMap<String, String>,
    cards: crate::claude_cards::Presentation,
    /// Prompts shown from their delivery into the running turn: a user
    /// record with the same text later in that turn is the same prompt.
    delivered: Vec<String>,
}

/// The reader of one JSONL transcript file.
pub struct JsonlViewer {
    reader: Reader,
    tail: Tail,
    subagent: bool,
    encrypted_history: bool,
    readable: bool,
}

/// What every message of one record shares.
struct RecordAt<'a> {
    ts: u64,
    phase: &'a str,
}

/// What distinguishes one message of a record: its role, kind and tool.
struct Part<'a> {
    role: Role,
    kind: MessageKind,
    tool: (&'a str, &'a str),
}

impl Part<'_> {
    fn text(role: Role) -> Self {
        Part {
            role,
            kind: MessageKind::Text,
            tool: ("", ""),
        }
    }
}

impl JsonlViewer {
    pub fn open(
        discovered: &Discovered,
        records: &'static Records,
        hooks: &'static dyn Hooks,
    ) -> Self {
        let mut reader = Reader::new(discovered.provider, records, hooks, discovered.meta.clone());
        reader.attachment_home = hooks.attachment_home(&discovered.path);
        // Only a separately discovered child file may include sidechain records.
        // A mixed parent transcript must keep filtering its embedded sidechains.
        reader.sidechain = hooks.child_sidechain() && discovered.parent_id.is_some();
        // A log of Zstandard frames is decoded as it is read.
        let tail = Tail::open(&discovered.path);
        Self {
            reader,
            tail,
            subagent: discovered.hidden,
            encrypted_history: false,
            readable: false,
        }
    }
}

impl Reader {
    pub fn new(
        provider: Provider,
        records: &'static Records,
        hooks: &'static dyn Hooks,
        meta: SessionMeta,
    ) -> Self {
        Self {
            provider,
            sidechain: false,
            attachment_home: None,
            records,
            hooks,
            usage: Default::default(),
            meta,
            state: SessionState::Idle,
            custom_title: false,
            bootstrap: records.bootstrap_until.is_some(),
            calls: HashMap::new(),
            cards: Default::default(),
            delivered: Vec::new(),
        }
    }

    pub fn provider(&self) -> Provider {
        self.provider
    }

    pub fn meta(&self) -> &SessionMeta {
        &self.meta
    }

    /// `meta().title` is a name the user gave the session.
    pub fn custom_title(&self) -> bool {
        self.custom_title
    }

    pub fn state(&self) -> SessionState {
        self.state
    }

    /// The turn the records leave open, as far as they go (ADR 0411).
    pub fn progress(&self) -> Option<muster_proto::v1::TurnProgress> {
        self.usage.progress()
    }

    /// The source was rewritten: earlier messages are void.
    pub fn reset(&mut self) {
        self.usage = Default::default();
        self.bootstrap = self.records.bootstrap_until.is_some();
        self.calls.clear();
        self.cards = Default::default();
        self.custom_title = false;
        self.delivered.clear();
    }

    /// The messages of records appended since the last read, each at its
    /// offset (a file position or an event sequence number), which names
    /// its messages; and whether the title, cwd or state changed.
    pub fn read(&mut self, records: &[(u64, Value)]) -> (Vec<Message>, bool) {
        let before = (self.meta.title.clone(), self.meta.cwd.clone(), self.state);
        let mut out = Vec::new();
        for (offset, record) in records {
            let normalized;
            let record = if self.sidechain && record["isSidechain"] == true {
                normalized = {
                    let mut value = record.clone();
                    value["isSidechain"] = Value::Bool(false);
                    value
                };
                &normalized
            } else {
                record
            };
            let summary = self.hooks.usage(&mut self.usage, *offset, record);
            // A new prompt may close an interrupted previous turn: its
            // summary then stays before the prompt in the transcript.
            let summary_first = self
                .records
                .summary_before
                .as_ref()
                .is_some_and(|m| m.matches(record));
            if summary_first && let Some(summary) = summary.clone() {
                out.push(summary);
            }
            self.ingest(*offset, record, &mut out);
            // A turn's outcome stays inside the turn its summary closes.
            if !self.bootstrap
                && let Some(outcome) = self.hooks.outcome(*offset, record)
            {
                out.push(outcome);
            }
            if !summary_first && let Some(summary) = summary {
                out.push(summary);
            }
        }
        let changed = before != (self.meta.title.clone(), self.meta.cwd.clone(), self.state);
        (out, changed)
    }

    /// One message of the record at `at`.
    fn message_of(at: &RecordAt<'_>, id: String, part: Part<'_>, text: String) -> Message {
        Message {
            id,
            role: part.role,
            kind: part.kind,
            text,
            ts_unix: at.ts,
            usage: None,
            phase: at.phase.to_string(),
            tool_name: part.tool.0.to_string(),
            tool_call_id: part.tool.1.to_string(),
            questions: Vec::new(),
            preview_jpegs: Vec::new(),
            tool_status: String::new(),
        }
    }

    /// The output of a command the person ran (a shell command, a local
    /// slash command): a tool result with no call, in the tool's own words.
    fn command_message(at: &RecordAt<'_>, id: String, tool: &str, output: String) -> Message {
        let part = Part {
            role: Role::Tool,
            kind: MessageKind::ToolResult,
            tool: (tool, ""),
        };
        Self::message_of(at, id, part, format!("{tool}: {}", clip(&output, 16_384)))
    }

    fn tool_call(&mut self, value: &Value, id: String, at: &RecordAt<'_>) -> Message {
        let rule = &self.records.tool_call;
        let name = field(value, rule.name)
            .as_str()
            .unwrap_or("tool")
            .to_string();
        let call_id = field(value, rule.id).as_str().unwrap_or("").to_string();
        if !call_id.is_empty() {
            self.calls.insert(call_id.clone(), name.clone());
        }
        let args = first(value, rule.arguments);
        if self.hooks.cards() {
            self.cards.call(&call_id, &name, args);
        }
        let text = format!("{name} {}", clip(&compact(args), 16_384));
        let part = Part {
            role: Role::Assistant,
            kind: MessageKind::ToolCall,
            tool: (&name, &call_id),
        };
        Self::message_of(at, id, part, text)
    }

    fn tool_result(
        &mut self,
        value: &Value,
        metadata: &Value,
        id: String,
        at: &RecordAt<'_>,
    ) -> Option<Message> {
        let rule = &self.records.tool_result;
        let call_id = field(value, rule.id).as_str().unwrap_or("").to_string();
        let name = self.calls.remove(&call_id).unwrap_or_else(|| "tool".into());
        if self.hooks.cards() {
            if let Some(body) = self.cards.result(&call_id, value, metadata) {
                return Some(Self::message_of(
                    at,
                    id,
                    Part {
                        role: Role::Assistant,
                        kind: MessageKind::ProviderCard,
                        tool: (&name, &call_id),
                    },
                    body,
                ));
            }
        }
        let output = clip(&output_text(field(value, rule.output)), 16_384);
        if output.trim().is_empty() {
            return None;
        }
        let error = rule
            .error
            .is_some_and(|path| field(value, path).as_bool() == Some(true));
        let interaction = rule.interaction_tools.contains(&name.as_str());
        let text = if error {
            format!("{name} (error): {output}")
        } else {
            format!("{name}: {output}")
        };
        let (role, kind) = if interaction {
            (Role::Assistant, MessageKind::Interaction)
        } else {
            (Role::Tool, MessageKind::ToolResult)
        };
        let part = Part {
            role,
            kind,
            tool: (&name, &call_id),
        };
        let mut message = Self::message_of(at, id, part, text);
        // Only a grammar that records failure can say a call succeeded.
        if rule.error.is_some() && kind == MessageKind::ToolResult {
            message.tool_status = if error { "failed" } else { "completed" }.into();
        }
        Some(message)
    }

    fn image_message(&self, block: &Value, at: &RecordAt<'_>, id: String, role: Role) -> Message {
        let preview = self.hooks.image(block, self.attachment_home.as_deref());
        let caption = if preview.is_some() {
            "Image"
        } else {
            crate::inline_image::UNAVAILABLE
        };
        let mut m = Self::message_of(at, id, Part::text(role), caption.into());
        m.preview_jpegs.extend(preview);
        m
    }

    fn result_images(&self, value: &Value, at: &RecordAt<'_>, id: &str, out: &mut Vec<Message>) {
        for (index, block) in field(value, self.records.tool_result.output)
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            if self
                .records
                .message
                .media_blocks
                .contains(&block["type"].as_str().unwrap_or(""))
            {
                out.push(self.image_message(
                    block,
                    at,
                    format!("{id}:result-image:{index}"),
                    Role::System,
                ));
            }
        }
    }

    fn ingest(&mut self, offset: u64, record: &Value, out: &mut Vec<Message>) {
        let records = self.records;
        if skipped(records, record) {
            return;
        }
        if self.meta.cwd.as_os_str().is_empty()
            && let Some(cwd) = first(record, records.cwd).as_str()
        {
            self.meta.cwd = PathBuf::from(cwd);
        }
        if let Some((title, custom)) = self.hooks.title(record) {
            if custom || !self.custom_title {
                self.meta.title = title;
                self.custom_title |= custom;
            }
            return;
        }
        if self.bootstrap
            && let Some(until) = &records.bootstrap_until
            && until.matches(record)
        {
            self.bootstrap = false;
            self.calls.clear();
            self.cards = Default::default();
        }
        let ts = timestamp(records, record);
        let id = offset.to_string();
        // The turn phase a message or tool record reports, if the grammar
        // has one; tool records keep the message envelope.
        let phase = records
            .message
            .phase
            .map(|p| {
                field(records.message.envelope(record), p)
                    .as_str()
                    .unwrap_or("")
                    .to_string()
            })
            .unwrap_or_default();
        let at = RecordAt { ts, phase: &phase };
        let ends = records.turn.ends(record);
        let starts = records
            .turn
            .started
            .as_ref()
            .is_some_and(|m| m.matches(record));
        // Messages of this record, buffered so the bootstrap can drop them
        // and a turn end can mark its final answer.
        let mut messages: Vec<Message> = Vec::new();
        let mut user_sent = false;
        if records.message.when.matches(record) {
            let envelope = records.message.envelope(record);
            let rule = &records.message;
            let role = field(envelope, rule.role)
                .as_str()
                .or_else(|| rule.role_fallback.and_then(|p| field(record, p).as_str()));
            let role = match (role, rule.other_roles) {
                (Some("user"), _) => Role::User,
                (Some("assistant"), _) => Role::Assistant,
                (_, OtherRoles::Assistant) => Role::Assistant,
                (_, OtherRoles::Skip) => return,
            };
            let content = field(envelope, rule.content);
            let block_id = |i: usize| {
                if i == 0 {
                    id.clone()
                } else {
                    format!("{id}:{i}")
                }
            };
            // A command the person ran records its output as a user record.
            let hooks = self.hooks;
            let command_output =
                move |raw: &str| (role == Role::User).then(|| hooks.command_output(raw))?;
            match content {
                Value::String(raw) => {
                    if let Some((tool, output)) = command_output(raw) {
                        messages.push(Self::command_message(&at, id.clone(), tool, output));
                    } else {
                        let text = self.hooks.text(role, raw);
                        if !text.trim().is_empty() {
                            messages.push(Self::message_of(
                                &at,
                                id.clone(),
                                Part::text(role),
                                text,
                            ));
                        }
                    }
                    user_sent = role == Role::User;
                }
                Value::Array(blocks) => {
                    let mut texts = 0usize;
                    let mut user_images = Vec::new();
                    for (i, block) in blocks.iter().enumerate() {
                        let kind = block["type"].as_str().unwrap_or("");
                        if rule.media_blocks.contains(&kind) {
                            let m = self.image_message(block, &at, format!("{id}:image:{i}"), role);
                            if role == Role::User {
                                user_images.push(m);
                            } else {
                                messages.push(m);
                            }
                        } else if let Some(text) = self.hooks.other_block(kind, block) {
                            messages.push(Self::message_of(
                                &at,
                                block_id(i),
                                Part::text(Role::System),
                                text,
                            ));
                        } else if rule.text_blocks.contains(&kind) {
                            let index = match rule.block_ids {
                                BlockIds::All => i,
                                BlockIds::Text => texts,
                            };
                            let raw = block["text"].as_str().unwrap_or("");
                            if raw.is_empty() && rule.block_ids == BlockIds::Text {
                                continue;
                            }
                            texts += 1;
                            if let Some((tool, output)) = command_output(raw) {
                                messages.push(Self::command_message(
                                    &at,
                                    block_id(index),
                                    tool,
                                    output,
                                ));
                                continue;
                            }
                            let text = self.hooks.text(role, raw);
                            if text.trim().is_empty() {
                                continue;
                            }
                            messages.push(Self::message_of(
                                &at,
                                block_id(index),
                                Part::text(role),
                                text,
                            ));
                        } else if role == Role::Assistant && rule.reasoning_blocks.contains(&kind) {
                            // The grammar requires `block_ids = "all"` here.
                            let field = if kind == "thinking" {
                                "thinking"
                            } else {
                                "text"
                            };
                            let text = block[field].as_str().unwrap_or("").trim();
                            if !text.is_empty() {
                                let mut message = Self::message_of(
                                    &at,
                                    block_id(i),
                                    Part::text(role),
                                    text.to_string(),
                                );
                                message.phase = "reasoning".into();
                                messages.push(message);
                            }
                        } else if matches!(records.tool_call.at, Where::Block(t) if t == kind) {
                            let message = self.tool_call(block, block_id(i), &at);
                            messages.push(message);
                        } else if matches!(records.tool_result.at, Where::Block(t) if t == kind) {
                            if let Some(message) =
                                self.tool_result(block, &record["toolUseResult"], block_id(i), &at)
                            {
                                if message.kind == MessageKind::ProviderCard
                                    && message.tool_name == crate::claude_cards::WRAP
                                {
                                    if let Some(plan) = self.cards.plan_body() {
                                        messages.push(Self::message_of(
                                            &at,
                                            block_id(blocks.len() + i),
                                            Part {
                                                role: Role::Assistant,
                                                kind: MessageKind::ProviderCard,
                                                tool: (
                                                    crate::claude_cards::PLAN,
                                                    &message.tool_call_id,
                                                ),
                                            },
                                            plan,
                                        ));
                                    }
                                }
                                messages.push(message);
                            }
                            self.result_images(block, &at, &block_id(i), &mut messages);
                        }
                    }
                    // Keep a caption and its images in one user turn. Preserve the
                    // original text ID used by saved anchors and history cursors.
                    for image in user_images {
                        if let Some(caption) = messages.iter_mut().rev().find(|m| {
                            m.role == Role::User
                                && m.kind == MessageKind::Text
                                && m.preview_jpegs.len() < crate::inline_image::MAX_PREVIEWS
                        }) {
                            if image.preview_jpegs.is_empty() {
                                caption.text.push('\n');
                                caption.text.push_str(crate::inline_image::UNAVAILABLE);
                            }
                            caption.preview_jpegs.extend(image.preview_jpegs);
                        } else {
                            messages.push(image);
                        }
                    }
                }
                _ => {}
            }
            if role == Role::User && !self.delivered.is_empty() {
                // Shown already from its delivery into the running turn.
                let delivered = &mut self.delivered;
                messages.retain(|m| {
                    let same = (m.role == Role::User && m.kind == MessageKind::Text)
                        .then(|| delivered.iter().position(|t| *t == m.text))
                        .flatten();
                    if let Some(index) = same {
                        delivered.remove(index);
                    }
                    same.is_none()
                });
            }
            if role == Role::User && messages.iter().any(|m| m.kind == MessageKind::Text) {
                user_sent = true;
            }
            let last_step = records.turn.final_without_calls
                && role == Role::Assistant
                && !messages.iter().any(|m| m.kind == MessageKind::ToolCall);
            if (ends && records.turn.mark_final) || last_step {
                for message in messages
                    .iter_mut()
                    .filter(|m| m.kind == MessageKind::Text && m.phase != "reasoning")
                {
                    message.phase = "final_answer".into();
                }
            }
        } else if let Some(text) = self.hooks.reasoning_summary(record) {
            let mut message = Self::message_of(&at, id.clone(), Part::text(Role::Assistant), text);
            message.phase = "reasoning".into();
            messages.push(message);
        } else if let Where::Record(m) = &records.tool_call.at
            && m.matches(record)
        {
            let envelope = records.message.envelope(record);
            let message = self.tool_call(envelope, id.clone(), &at);
            messages.push(message);
        } else if let Where::Record(m) = &records.tool_result.at
            && m.matches(record)
        {
            let envelope = records.message.envelope(record);
            if let Some(message) = self.tool_result(envelope, &Value::Null, id.clone(), &at) {
                messages.push(message);
            }
            self.result_images(envelope, &at, &id, &mut messages);
        } else if let Some(text) = self.hooks.delivered_prompt(record) {
            messages.push(Self::message_of(
                &at,
                id.clone(),
                Part::text(Role::User),
                text.clone(),
            ));
            self.delivered.push(text);
            user_sent = true;
        } else if let Some(text) = self.hooks.notice(record) {
            messages.push(Self::message_of(
                &at,
                id.clone(),
                Part::text(Role::System),
                text,
            ));
        }
        if starts {
            self.state = SessionState::Running;
        }
        if ends {
            self.state = SessionState::Idle;
            // A prompt delivered into a turn is written as a user record, if
            // at all, before the turn ends.
            self.delivered.clear();
        }
        if self.bootstrap {
            return;
        }
        if records.turn.user_text_starts && user_sent && !ends {
            self.state = SessionState::Running;
        }
        if self.meta.title.starts_with("session ")
            && let Some(prompt) = messages
                .iter()
                .find(|m| m.role == Role::User && m.kind == MessageKind::Text)
        {
            self.meta.title = crate::model::title_from(&prompt.text);
        }
        out.extend(messages);
    }
}

impl Viewer for JsonlViewer {
    fn provider(&self) -> Provider {
        self.reader.provider
    }
    fn meta(&self) -> &SessionMeta {
        &self.reader.meta
    }
    fn custom_title(&self) -> bool {
        self.reader.custom_title
    }
    fn state(&self) -> SessionState {
        self.reader.state
    }
    fn progress(&self) -> Option<muster_proto::v1::TurnProgress> {
        self.reader.progress()
    }
    fn transcript_notice(&self) -> &str {
        if self.subagent && self.encrypted_history && !self.readable {
            "This subagent's local record contains only an encrypted summary. Readable messages are not available yet."
        } else {
            ""
        }
    }
    fn path(&self) -> &Path {
        self.tail.path()
    }
    fn poll(&mut self) -> std::io::Result<Polled> {
        let previous_notice = self.transcript_notice().to_owned();
        let read = self.tail.read()?;
        let mut polled = Polled::default();
        if read.truncated {
            self.reader.reset();
            self.encrypted_history = false;
            self.readable = false;
            polled.reset = true;
        }
        self.encrypted_history |= read.records.iter().any(|(_, r)| {
            r["type"] == "response_item"
                && r["payload"]["type"] == "compaction"
                && r["payload"]["encrypted_content"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty())
        });
        let (messages, meta_changed) = self.reader.read(&read.records);
        self.readable |= !messages.is_empty();
        polled.messages = messages;
        polled.state = Some(self.reader.state);
        polled.meta_changed = meta_changed || previous_notice != self.transcript_notice();
        Ok(polled)
    }
}
