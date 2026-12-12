//! A chat session's journal: `journal_items` rows of the session's current
//! epoch, each a JSON item `{itemId, revision, body, sequence, observedAt}`.
//! Orca rewrites a row in place while its item changes (a streaming reply,
//! a turn that ends, a prompt that is answered) and raises `revision`, so a
//! reader keys on `(itemId, revision)` and orders by
//! `(sequence, sequence_index, ordinal)`.
//!
//! A session's history is its own rows: hidden rows and sub-agent rows are
//! left out, as Orca's own transcript leaves them out. A sub-agent's rows
//! (the ones Orca attributes to a producer, `producer_agent_id`) are read
//! apart, as that sub-agent's history ([`Whose`]). A prompt that reads
//! `pending` here was pending when the row was written; whether it can
//! still be answered is the live interface's to say.

use std::path::Path;

use muster_proto::v1::{InteractionQuestion, QuestionOption};
use serde_json::Value;

use super::store::open;
use crate::Error;
use crate::model::{Message, MessageKind, Role};
use crate::text::{clip, compact};

const MAX_TEXT: usize = 16_384;
/// The most rows one read returns.
pub const MAX_PAGE: usize = 500;

fn io(error: rusqlite::Error) -> Error {
    Error::Io(error.to_string())
}

/// A row's place in its epoch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Cursor {
    pub sequence: i64,
    pub index: i64,
    pub ordinal: i64,
}

/// One journal row.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub revision: i64,
    pub at: Cursor,
    pub observed_ms: i64,
    /// Orca still marks the row running, pending, or doing live work.
    pub unsettled: bool,
    pub body: Value,
}

/// One read of a session's journal.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Page {
    /// The epoch the rows belong to; empty when the session has no journal
    /// yet. A different epoch than the last read voids every earlier row.
    pub epoch: String,
    pub items: Vec<Item>,
    /// What the statement returned, the rows left out of `items` included:
    /// how many rows, the sum of their revisions and the place of the last
    /// one. A reader records these as what it read and continues after
    /// `last`, so its record is of the rows this read saw and of no later
    /// state of them.
    pub rows: usize,
    pub revisions: i64,
    pub last: Option<Cursor>,
}

/// Whose rows of a session's journal a read takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose<'a> {
    /// The session's own agent: root rows no producer is named for.
    Own,
    /// One sub-agent, by the id Orca attributes its rows to.
    Subagent(&'a str),
}

impl<'a> Whose<'a> {
    fn producer(self) -> Option<&'a str> {
        match self {
            Whose::Own => None,
            Whose::Subagent(agent) => Some(agent),
        }
    }

    /// The columns say whose row it is and the payload is checked as well:
    /// a row whose payload names a producer is not the session's own, and
    /// is a sub-agent's only when it names that sub-agent.
    fn wrote(self, payload: &Value) -> bool {
        let named = payload["agentId"].as_str().filter(|id| !id.is_empty());
        named.is_none() || named == self.producer()
    }
}

/// The rows [`Whose`] selects; `?N` is the producer, null for the
/// session's own rows.
macro_rules! whose {
    ($n:literal) => {
        concat!(
            "hidden = 0 AND ((?",
            $n,
            " IS NULL AND root = 1 AND subagent_row = 0) OR (?",
            $n,
            " IS NOT NULL AND producer_agent_id = ?",
            $n,
            "))"
        )
    };
}

/// The most sub-agents listed in one read of the store.
const MAX_SUBAGENTS: i64 = 4096;

/// The sub-agents that wrote visible rows in the current epoch of any
/// session: `(session, sub-agent)`, each session's in the order they first
/// wrote. One statement.
pub fn subagents(db: &Path) -> Result<Vec<(String, String)>, Error> {
    let conn = open(db)?;
    let mut statement = conn
        .prepare(
            "SELECT i.session_id, i.producer_agent_id
             FROM journal_items i
             JOIN journal_chat_state s ON s.session_id = i.session_id AND s.epoch = i.epoch
             WHERE i.hidden = 0 AND i.producer_agent_id IS NOT NULL AND i.producer_agent_id != ''
             GROUP BY i.session_id, i.producer_agent_id
             ORDER BY i.session_id, MIN(i.ordinal)
             LIMIT ?1",
        )
        .map_err(io)?;
    let rows = statement
        .query_map([MAX_SUBAGENTS], |row| Ok((row.get(0)?, row.get(1)?)))
        .map_err(io)?;
    rows.collect::<Result<_, _>>().map_err(io)
}

/// Reads up to `limit` of the session's own rows after `after` (from the
/// start when `None`), in journal order.
pub fn read(db: &Path, session: &str, after: Option<Cursor>, limit: usize) -> Result<Page, Error> {
    read_of(db, session, Whose::Own, after, limit)
}

/// [`read`] for the rows `whose` selects. Two single statements, no
/// transaction kept open.
pub fn read_of(
    db: &Path,
    session: &str,
    whose: Whose<'_>,
    after: Option<Cursor>,
    limit: usize,
) -> Result<Page, Error> {
    let conn = open(db)?;
    let epoch: Option<String> = conn
        .query_row(
            "SELECT epoch FROM journal_chat_state WHERE session_id = ?1",
            [session],
            |row| row.get(0),
        )
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(io(other)),
        })?;
    let Some(epoch) = epoch else {
        return Ok(Page::default());
    };
    let after = after.unwrap_or(Cursor {
        sequence: -1,
        index: -1,
        ordinal: -1,
    });
    let mut statement = conn
        .prepare(concat!(
            "SELECT item_id, revision, sequence, sequence_index, ordinal,
                    lifecycle_state, live_work, payload_json
             FROM journal_items
             WHERE session_id = ?1 AND epoch = ?2
               AND (sequence, sequence_index, ordinal) > (?3, ?4, ?5)
               AND ",
            whose!("7"),
            " ORDER BY sequence, sequence_index, ordinal
             LIMIT ?6"
        ))
        .map_err(io)?;
    let rows = statement
        .query_map(
            rusqlite::params![
                session,
                epoch,
                after.sequence,
                after.index,
                after.ordinal,
                limit.clamp(1, MAX_PAGE) as i64,
                whose.producer()
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    Cursor {
                        sequence: row.get(2)?,
                        index: row.get(3)?,
                        ordinal: row.get(4)?,
                    },
                    row.get::<_, Option<String>>(5)?,
                    row.get::<_, i64>(6)?,
                    row.get::<_, String>(7)?,
                ))
            },
        )
        .map_err(io)?;
    let mut items = Vec::new();
    let (mut count, mut revisions, mut last) = (0, 0i64, None);
    for row in rows {
        let (id, revision, at, lifecycle, live_work, payload) = row.map_err(io)?;
        count += 1;
        revisions += revision;
        last = Some(at);
        // A row that does not parse is skipped, not fatal: the rows after it
        // are still the session's history.
        let Ok(payload) = serde_json::from_str::<Value>(&payload) else {
            continue;
        };
        // The column says whose row it is; the payload is checked as well.
        if !whose.wrote(&payload) {
            continue;
        }
        items.push(Item {
            id,
            revision,
            at,
            observed_ms: payload["observedAt"].as_i64().unwrap_or(0),
            unsettled: live_work != 0
                || matches!(lifecycle.as_deref(), Some("running" | "pending")),
            body: payload["body"].clone(),
        });
    }
    Ok(Page {
        epoch,
        items,
        rows: count,
        revisions,
        last,
    })
}

/// The turn a session's journal names last.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    pub id: String,
    /// Orca's own word for it: `running`, `completed`, `interrupted`,
    /// `unverifiable`, or one a newer Orca wrote.
    pub state: String,
}

/// What a session is waiting on, read without walking its history.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Waiting {
    /// Approvals and questions nobody has answered, oldest first.
    pub prompts: Vec<Prompt>,
    pub turn: Option<Turn>,
}

/// The unanswered prompts and the last turn of the session's current
/// epoch. Prompts raised inside a subagent are not read here, as they are
/// not in [`read`]; whether Orca surfaces those on the root is not
/// confirmed on a running instance (ADR 0340).
pub fn waiting(db: &Path, session: &str) -> Result<Waiting, Error> {
    let conn = open(db)?;
    let mut statement = conn
        .prepare(
            "SELECT i.item_id, i.revision, i.payload_json
             FROM journal_items i
             JOIN journal_chat_state s ON s.session_id = i.session_id AND s.epoch = i.epoch
             WHERE i.session_id = ?1 AND i.kind IN ('approval', 'question')
               AND i.hidden = 0 AND i.root = 1 AND i.subagent_row = 0
             ORDER BY i.sequence, i.sequence_index, i.ordinal",
        )
        .map_err(io)?;
    let rows = statement
        .query_map([session], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
            ))
        })
        .map_err(io)?;
    let mut prompts = Vec::new();
    for row in rows {
        let (id, revision, payload) = row.map_err(io)?;
        let Ok(payload) = serde_json::from_str::<Value>(&payload) else {
            continue;
        };
        if payload["agentId"].as_str().is_some_and(|id| !id.is_empty()) {
            continue;
        }
        let item = Item {
            id,
            revision,
            at: Cursor::default(),
            observed_ms: 0,
            unsettled: true,
            body: payload["body"].clone(),
        };
        prompts.extend(prompt(&item).filter(|prompt| prompt.state == "pending"));
    }
    let turn: Option<String> = conn
        .query_row(
            "SELECT i.payload_json
             FROM journal_items i
             JOIN journal_chat_state s ON s.session_id = i.session_id AND s.epoch = i.epoch
             WHERE i.session_id = ?1 AND i.kind = 'turn'
             ORDER BY i.sequence DESC, i.sequence_index DESC, i.ordinal DESC
             LIMIT 1",
            [session],
            |row| row.get(0),
        )
        .or_else(|error| match error {
            rusqlite::Error::QueryReturnedNoRows => Ok(None),
            other => Err(io(other)),
        })?;
    let turn = turn
        .and_then(|payload| serde_json::from_str::<Value>(&payload).ok())
        .and_then(|payload| {
            let body = &payload["body"];
            let id = text(&body["turnId"]);
            (!id.is_empty()).then(|| Turn {
                id: id.to_owned(),
                state: text(&body["state"]).to_owned(),
            })
        });
    Ok(Waiting { prompts, turn })
}

/// How many visible rows sit at or before `upto` in `epoch`, and the sum of
/// their revisions. A reader that showed those rows compares this with what
/// it saw last: any difference means a shown row was revised, moved or
/// removed, whether or not Orca gave the revision a new sequence.
pub fn prefix(db: &Path, session: &str, epoch: &str, upto: Cursor) -> Result<(i64, i64), Error> {
    prefix_of(db, session, Whose::Own, epoch, upto)
}

/// [`prefix`] for the rows `whose` selects.
pub fn prefix_of(
    db: &Path,
    session: &str,
    whose: Whose<'_>,
    epoch: &str,
    upto: Cursor,
) -> Result<(i64, i64), Error> {
    open(db)?
        .query_row(
            concat!(
                "SELECT COUNT(*), COALESCE(SUM(revision), 0)
             FROM journal_items
             WHERE session_id = ?1 AND epoch = ?2
               AND (sequence, sequence_index, ordinal) <= (?3, ?4, ?5)
               AND ",
                whose!("6")
            ),
            rusqlite::params![
                session,
                epoch,
                upto.sequence,
                upto.index,
                upto.ordinal,
                whose.producer()
            ],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .map_err(io)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

/// The prose of a message's blocks; an image is named, not shown.
fn prose(blocks: &Value) -> String {
    let mut parts = Vec::new();
    for block in blocks.as_array().map(Vec::as_slice).unwrap_or_default() {
        match text(&block["type"]) {
            "text" => {
                let text = text(&block["text"]).trim();
                if !text.is_empty() {
                    parts.push(text.to_owned());
                }
            }
            "image-ref" => parts.push("[image]".to_owned()),
            _ => {}
        }
    }
    parts.join("\n\n")
}

fn message(item: &Item, suffix: &str, role: Role, kind: MessageKind, text: String) -> Message {
    Message {
        id: format!("{}{suffix}", item.id),
        role,
        kind,
        text: clip(&text, MAX_TEXT),
        ts_unix: (item.observed_ms.max(0) as u64) / 1000,
        usage: None,
        phase: String::new(),
        tool_name: String::new(),
        tool_call_id: String::new(),
        tool_status: String::new(),
        questions: Vec::new(),
        preview_jpegs: Vec::new(),
        text_text: None,
    }
}

/// A tool call's state in Muster's vocabulary; empty for a state this build
/// does not know.
fn tool_status(state: &str) -> &'static str {
    match state {
        "running" | "pending" => "running",
        "completed" | "success" => "completed",
        "failed" | "error" => "failed",
        "interrupted" | "cancelled" | "canceled" => "interrupted",
        _ => "",
    }
}

fn tool_call(item: &Item, suffix: &str, call: &Value, state: &str) -> Message {
    let input = &call["input"];
    let input = if input.is_null() {
        String::new()
    } else {
        compact(input)
    };
    let mut out = message(item, suffix, Role::Assistant, MessageKind::ToolCall, input);
    out.tool_name = text(&call["name"]).to_owned();
    out.tool_call_id = match text(&call["callId"]) {
        "" => format!("{}{suffix}", item.id),
        id => id.to_owned(),
    };
    out.tool_status = tool_status(state).into();
    out
}

fn options(value: &Value) -> Vec<QuestionOption> {
    value
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .map(|option| QuestionOption {
            id: text(&option["id"]).to_owned(),
            label: text(&option["label"]).to_owned(),
            description: text(&option["description"]).to_owned(),
            description_text: None,
        })
        .collect()
}

/// An approval or a question, as the journal recorded it.
#[derive(Clone, Debug, PartialEq)]
pub struct Prompt {
    /// The item to answer, with the revision the answer must name.
    pub item_id: String,
    pub revision: i64,
    pub approval: bool,
    /// `pending`, `resolved`, `cancelled`, or a state a newer Orca wrote.
    pub state: String,
    pub title: String,
    pub questions: Vec<InteractionQuestion>,
}

/// The prompt an item carries, if it is an approval or a question.
pub fn prompt(item: &Item) -> Option<Prompt> {
    let body = &item.body;
    let (approval, title, questions) = match text(&body["kind"]) {
        "approval" => {
            let mut prompt = text(&body["title"]).to_owned();
            for extra in [&body["description"], &body["detail"]] {
                let extra = text(extra).trim();
                if !extra.is_empty() {
                    prompt.push_str("\n\n");
                    prompt.push_str(extra);
                }
            }
            let header = match text(&body["displayName"]) {
                "" => text(&body["toolName"]),
                name => name,
            };
            let question = InteractionQuestion {
                id: String::new(),
                header: header.to_owned(),
                prompt: clip(&prompt, MAX_TEXT),
                options: options(&body["options"]),
                multi_select: false,
                allow_text: false,
                header_text: None,
            };
            (true, text(&body["title"]).to_owned(), vec![question])
        }
        "question" => {
            let questions = match body["questions"].as_array().filter(|list| !list.is_empty()) {
                Some(list) => list
                    .iter()
                    .map(|question| InteractionQuestion {
                        id: text(&question["id"]).to_owned(),
                        header: text(&question["header"]).to_owned(),
                        prompt: text(&question["question"]).to_owned(),
                        options: options(&question["options"]),
                        multi_select: question["multiSelect"].as_bool().unwrap_or(false),
                        allow_text: !question["freeTextQuestionId"].is_null()
                            || !question["freeTextInput"].is_null(),
                        header_text: None,
                    })
                    .collect(),
                // The single-question form: Orca's own answer path names it
                // by its free-text id, else `q1`.
                None => vec![InteractionQuestion {
                    id: match text(&body["freeTextQuestionId"]) {
                        "" => "q1".to_owned(),
                        id => id.to_owned(),
                    },
                    header: String::new(),
                    prompt: text(&body["question"]).to_owned(),
                    options: options(&body["options"]),
                    multi_select: false,
                    allow_text: !body["freeTextQuestionId"].is_null()
                        || !body["freeTextInput"].is_null(),
                    header_text: None,
                }],
            };
            (false, text(&body["question"]).to_owned(), questions)
        }
        _ => return None,
    };
    Some(Prompt {
        item_id: item.id.clone(),
        revision: item.revision,
        approval,
        state: text(&body["resolution"]["state"]).to_owned(),
        title,
        questions,
    })
}

/// The transcript messages one item stands for; empty for an item that is
/// not conversation (reasoning, lifecycle markers, a turn that simply
/// completed, a kind this build does not know).
pub fn messages(item: &Item) -> Vec<Message> {
    let body = &item.body;
    match text(&body["kind"]) {
        "message" => {
            let role = match text(&body["role"]) {
                // A user-role message Orca attributes to another agent, a
                // bot or an automation was not typed by the person.
                "user" if !body["from"].is_null() || !body["origin"].is_null() => Role::System,
                "user" => Role::User,
                "assistant" => Role::Assistant,
                _ => return Vec::new(),
            };
            let mut out = Vec::new();
            let prose = prose(&body["blocks"]);
            if !prose.is_empty() {
                out.push(message(item, "", role, MessageKind::Text, prose));
            }
            let blocks = body["blocks"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default();
            for (index, block) in blocks.iter().enumerate() {
                match text(&block["type"]) {
                    "tool-call" => out.push(tool_call(item, &format!("#{index}"), block, "")),
                    "tool-result" => {
                        let mut result = message(
                            item,
                            &format!("#{index}"),
                            Role::Tool,
                            MessageKind::ToolResult,
                            text(&block["output"]).to_owned(),
                        );
                        if block["isError"].as_bool() == Some(true) {
                            result.tool_status = "failed".into();
                        }
                        out.push(result);
                    }
                    _ => {}
                }
            }
            out
        }
        "tool-call" => {
            let mut out = vec![tool_call(item, "", body, text(&body["state"]))];
            let output = &body["output"];
            let head = text(&output["head"]);
            if !head.trim().is_empty() {
                let mut shown = head.to_owned();
                if output["truncated"].as_bool() == Some(true) {
                    shown.push('…');
                }
                let mut result =
                    message(item, "#output", Role::Tool, MessageKind::ToolResult, shown);
                result.tool_name = out[0].tool_name.clone();
                result.tool_call_id = out[0].tool_call_id.clone();
                result.tool_status = out[0].tool_status.clone();
                out.push(result);
            }
            out
        }
        "diff" => {
            let paths = match body["paths"].as_array().filter(|paths| !paths.is_empty()) {
                Some(paths) => paths.iter().map(text).collect::<Vec<_>>().join("\n"),
                None => text(&body["path"]).to_owned(),
            };
            let mut call = message(item, "", Role::Assistant, MessageKind::ToolCall, paths);
            call.tool_name = "diff".into();
            call.tool_call_id = item.id.clone();
            call.tool_status = "completed".into();
            let mut patch = text(&body["patch"]["head"]).to_owned();
            if patch.trim().is_empty() {
                return vec![call];
            }
            if body["patch"]["truncated"].as_bool() == Some(true) {
                patch.push('…');
            }
            let mut result = message(item, "#patch", Role::Tool, MessageKind::ToolResult, patch);
            result.tool_name = "diff".into();
            result.tool_call_id = item.id.clone();
            result.tool_status = "completed".into();
            vec![call, result]
        }
        "approval" | "question" => {
            let Some(prompt) = prompt(item) else {
                return Vec::new();
            };
            let resolution = &body["resolution"];
            let mut shown = prompt.title.clone();
            match prompt.state.as_str() {
                "pending" => {}
                "resolved" => {
                    let chosen = text(&resolution["selectedOptionId"]);
                    let label = prompt
                        .questions
                        .iter()
                        .flat_map(|question| &question.options)
                        .find(|option| option.id == chosen)
                        .map(|option| option.label.as_str())
                        .unwrap_or(chosen);
                    if !label.is_empty() {
                        shown.push_str("\n→ ");
                        shown.push_str(label);
                    }
                }
                other => {
                    shown.push_str("\n(");
                    shown.push_str(other);
                    shown.push(')');
                }
            }
            let mut out = message(item, "", Role::Assistant, MessageKind::Interaction, shown);
            out.tool_name = text(&body["toolName"]).to_owned();
            out.tool_status = match prompt.state.as_str() {
                "pending" => "running",
                "resolved" => "completed",
                _ => "interrupted",
            }
            .into();
            out.questions = prompt.questions;
            vec![out]
        }
        "status" => {
            let marker = ["turnLifecycle", "providerFrame", "presentation"]
                .iter()
                .any(|key| !body[*key].is_null());
            let shown = if !body["contextClear"].is_null() {
                "Context cleared".to_owned()
            } else {
                text(&body["text"]).trim().to_owned()
            };
            if (marker && body["contextClear"].is_null()) || shown.is_empty() {
                return Vec::new();
            }
            vec![message(item, "", Role::System, MessageKind::Text, shown)]
        }
        "turn" => {
            let state = text(&body["state"]);
            let outcome = text(&body["outcome"]);
            let (status, shown) = match (state, outcome) {
                ("running", _) => return Vec::new(),
                (_, "failure") => ("failed", "Turn: failed"),
                ("interrupted", _) | (_, "cancellation" | "interruption") => {
                    ("interrupted", "Turn: interrupted")
                }
                ("unverifiable", _) | (_, "unconfirmed") => ("", "Turn: ended (outcome unknown)"),
                _ => return Vec::new(),
            };
            let mut out = message(
                item,
                "",
                Role::System,
                MessageKind::TurnStatus,
                shown.to_owned(),
            );
            out.tool_status = status.into();
            vec![out]
        }
        _ => Vec::new(),
    }
}

/// A message Orca holds in the session's queue.
#[derive(Clone, Debug, PartialEq)]
pub struct QueuedCard {
    pub message_id: String,
    pub revision: i64,
    /// `waiting` or `returned`.
    pub state: String,
    pub text: String,
}

/// The queued messages of the session's current epoch, in queue order. The
/// card payload was not observed on a real store (ADR 0340): the text is
/// read from the shapes Orca's schema allows and is empty when none fits.
pub fn queued(db: &Path, session: &str) -> Result<Vec<QueuedCard>, Error> {
    let conn = open(db)?;
    let mut statement = conn
        .prepare(
            "SELECT c.message_id, c.revision, c.state, c.payload_json
             FROM journal_queue_cards c
             JOIN journal_chat_state s ON s.session_id = c.session_id AND s.epoch = c.epoch
             WHERE c.session_id = ?1 AND c.state IN ('waiting', 'returned')
             ORDER BY c.position, c.message_id",
        )
        .map_err(io)?;
    let rows = statement
        .query_map([session], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
            ))
        })
        .map_err(io)?;
    let mut cards = Vec::new();
    for row in rows {
        let (message_id, revision, state, payload) = row.map_err(io)?;
        let payload = serde_json::from_str::<Value>(&payload).unwrap_or(Value::Null);
        cards.push(QueuedCard {
            message_id,
            revision,
            state,
            text: card_text(&payload),
        });
    }
    Ok(cards)
}

pub(super) fn card_text(payload: &Value) -> String {
    let body = &payload["body"];
    let shown = match body.as_str() {
        Some(body) => body.to_owned(),
        None if body["blocks"].is_array() => prose(&body["blocks"]),
        None => text(&payload["text"]).to_owned(),
    };
    clip(&shown, MAX_TEXT)
}

#[cfg(test)]
mod tests {
    use super::super::store::tests::{IDLE, store};
    use super::*;
    use rusqlite::Connection;
    use serde_json::json;
    use std::path::PathBuf;

    const EPOCH: &str = "epoch-1";

    fn journal(dir: &Path) -> PathBuf {
        let db = store(dir);
        Connection::open(&db)
            .unwrap()
            .execute(
                "INSERT INTO journal_chat_state (session_id, workspace_id, epoch) VALUES (?1, 'w', ?2)",
                [IDLE, EPOCH],
            )
            .unwrap();
        db
    }

    struct Row<'a> {
        id: &'a str,
        sequence: i64,
        revision: i64,
        lifecycle: Option<&'a str>,
        hidden: bool,
        subagent: bool,
        /// The sub-agent the row is attributed to; such a row is no root row.
        producer: Option<&'a str>,
        body: Value,
    }

    fn row(id: &str, sequence: i64, body: Value) -> Row<'_> {
        Row {
            id,
            sequence,
            revision: 0,
            lifecycle: None,
            hidden: false,
            subagent: false,
            producer: None,
            body,
        }
    }

    fn add(db: &Path, row: Row<'_>) {
        let mut payload = json!({"itemId": row.id, "revision": row.revision, "sequence": row.sequence,
            "observedAt": 1_764_201_600_000_i64 + row.sequence * 1000, "body": row.body});
        if let Some(producer) = row.producer {
            payload["agentId"] = json!(producer);
        }
        Connection::open(db)
            .unwrap()
            .execute(
                "INSERT INTO journal_items (session_id, epoch, item_id, ordinal, revision, sequence,
                   sequence_index, hidden, root, subagent_row, lifecycle_state, payload_json, kind,
                   producer_agent_id)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                rusqlite::params![
                    IDLE,
                    EPOCH,
                    row.id,
                    row.sequence,
                    row.revision,
                    row.sequence,
                    row.hidden,
                    !row.subagent && row.producer.is_none(),
                    row.subagent,
                    row.lifecycle,
                    payload.to_string(),
                    row.body["kind"].as_str(),
                    row.producer
                ],
            )
            .unwrap();
    }

    fn user(text: &str) -> Value {
        json!({"kind": "message", "role": "user", "blocks": [{"type": "text", "text": text}]})
    }

    fn only(db: &Path) -> Item {
        let mut page = read(db, IDLE, None, 10).unwrap();
        assert_eq!(page.items.len(), 1);
        page.items.remove(0)
    }

    #[test]
    fn rows_come_in_journal_order_and_page_by_cursor() {
        let dir = tempfile::tempdir().unwrap();
        let db = journal(dir.path());
        add(&db, row("c", 9, user("third")));
        add(&db, row("a", 3, user("first")));
        add(&db, row("b", 6, user("second")));
        let first = read(&db, IDLE, None, 2).unwrap();
        assert_eq!(first.epoch, EPOCH);
        assert_eq!(
            first
                .items
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        let rest = read(&db, IDLE, Some(first.items[1].at), 10).unwrap();
        assert_eq!(rest.items.len(), 1);
        assert_eq!(rest.items[0].id, "c");
        assert_eq!(rest.items[0].observed_ms, 1_764_201_609_000);
        assert!(
            read(&db, IDLE, Some(rest.items[0].at), 10)
                .unwrap()
                .items
                .is_empty()
        );
    }

    #[test]
    fn a_session_without_a_journal_reads_empty() {
        let dir = tempfile::tempdir().unwrap();
        let db = store(dir.path());
        assert_eq!(read(&db, IDLE, None, 10).unwrap(), Page::default());
        assert!(queued(&db, IDLE).unwrap().is_empty());
    }

    #[test]
    fn a_subagents_rows_are_read_apart_from_the_sessions_own() {
        let dir = tempfile::tempdir().unwrap();
        let db = journal(dir.path());
        let by = |producer, id, sequence, text| Row {
            producer: Some(producer),
            ..row(id, sequence, user(text))
        };
        add(&db, row("own-1", 1, user("start")));
        add(&db, by("agent-b", "b-1", 2, "b one"));
        add(&db, by("agent-a", "a-1", 3, "a one"));
        add(&db, row("own-2", 4, user("go on")));
        add(&db, by("agent-b", "b-2", 5, "b two"));
        add(
            &db,
            Row {
                hidden: true,
                ..by("agent-c", "c-1", 6, "never shown")
            },
        );
        // A row attributed to one sub-agent whose payload names another.
        add(&db, by("agent-a", "a-2", 7, "a two"));
        Connection::open(&db)
            .unwrap()
            .execute(
                "UPDATE journal_items SET producer_agent_id = 'agent-b' WHERE item_id = 'a-2'",
                [],
            )
            .unwrap();
        // Another epoch's rows name no sub-agent of this one.
        Connection::open(&db)
            .unwrap()
            .execute(
                "INSERT INTO journal_items (session_id, epoch, item_id, ordinal, revision, sequence,
                   sequence_index, root, producer_agent_id, payload_json)
                 VALUES (?1, 'older-epoch', 'old', 1, 0, 1, 0, 0, 'agent-old', '{}')",
                [IDLE],
            )
            .unwrap();

        // In the order they first wrote; one with hidden rows only is not
        // listed.
        let listed = subagents(&db).unwrap();
        let pair = |agent: &str| (IDLE.to_string(), agent.to_string());
        assert_eq!(listed, [pair("agent-b"), pair("agent-a")]);

        let ids = |whose| {
            let page = read_of(&db, IDLE, whose, None, 10).unwrap();
            let ids: Vec<String> = page.items.iter().map(|item| item.id.clone()).collect();
            (ids, page.rows)
        };
        assert_eq!(ids(Whose::Own), (vec!["own-1".into(), "own-2".into()], 2));
        assert_eq!(ids(Whose::Subagent("agent-a")).0, ["a-1"]);
        // The mismatched row is read and left out.
        assert_eq!(
            ids(Whose::Subagent("agent-b")),
            (vec!["b-1".into(), "b-2".into()], 3)
        );
        assert_eq!(ids(Whose::Subagent("agent-c")), (vec![], 0));

        // The check of what was read counts the same rows.
        let end = Cursor {
            sequence: 5,
            index: 0,
            ordinal: 5,
        };
        assert_eq!(prefix(&db, IDLE, EPOCH, end).unwrap().0, 2);
        let of = |agent| prefix_of(&db, IDLE, Whose::Subagent(agent), EPOCH, end).unwrap();
        assert_eq!(of("agent-b").0, 2);
        assert_eq!(of("agent-a").0, 1);
    }

    #[test]
    fn hidden_subagent_and_other_epoch_rows_are_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let db = journal(dir.path());
        add(&db, row("shown", 1, user("hello")));
        add(
            &db,
            Row {
                hidden: true,
                ..row("hidden", 2, user("x"))
            },
        );
        add(
            &db,
            Row {
                subagent: true,
                ..row("sub", 3, user("x"))
            },
        );
        let mut tagged = user("x");
        tagged["ignored"] = json!(true);
        Connection::open(&db)
            .unwrap()
            .execute(
                "INSERT INTO journal_items (session_id, epoch, item_id, ordinal, revision, sequence,
                   sequence_index, payload_json)
                 VALUES (?1, 'older-epoch', 'old', 1, 0, 1, 0, ?2)",
                rusqlite::params![IDLE, json!({"body": tagged}).to_string()],
            )
            .unwrap();
        // A root row whose payload still names a sub-agent.
        Connection::open(&db)
            .unwrap()
            .execute(
                "INSERT INTO journal_items (session_id, epoch, item_id, ordinal, revision, sequence,
                   sequence_index, payload_json)
                 VALUES (?1, ?2, 'named', 5, 0, 5, 0, ?3)",
                rusqlite::params![
                    IDLE,
                    EPOCH,
                    json!({"agentId": "agent-1", "body": user("x")}).to_string()
                ],
            )
            .unwrap();
        assert_eq!(only(&db).id, "shown");
    }

    #[test]
    fn messages_keep_their_item_id_and_role() {
        let dir = tempfile::tempdir().unwrap();
        let db = journal(dir.path());
        add(&db, row("u1", 1, user("  Fix the build  ")));
        let item = only(&db);
        let out = messages(&item);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, "u1");
        assert_eq!(out[0].role, Role::User);
        assert_eq!(out[0].kind, MessageKind::Text);
        assert_eq!(out[0].text, "Fix the build");
        assert_eq!(out[0].ts_unix, 1_764_201_601);
    }

    fn item(body: Value) -> Item {
        Item {
            id: "i1".into(),
            revision: 3,
            at: Cursor::default(),
            observed_ms: 1_764_201_600_000,
            unsettled: false,
            body,
        }
    }

    #[test]
    fn a_user_message_not_typed_by_the_person_is_a_system_row() {
        let mut body = user("Run the nightly check");
        body["origin"] = json!("automation-run");
        assert_eq!(messages(&item(body))[0].role, Role::System);
        let mut body = user("Worker report");
        body["from"] = json!({"kind": "agent"});
        assert_eq!(messages(&item(body))[0].role, Role::System);
    }

    #[test]
    fn reasoning_and_unknown_kinds_are_not_conversation() {
        let reasoning = json!({"kind": "message", "role": "reasoning",
            "blocks": [{"type": "text", "text": "thinking"}]});
        assert!(messages(&item(reasoning)).is_empty());
        assert!(messages(&item(json!({"kind": "agent-start", "task": "x"}))).is_empty());
        assert!(messages(&item(json!({"kind": "something-newer"}))).is_empty());
    }

    #[test]
    fn an_assistant_message_splits_into_text_and_tool_blocks() {
        let body = json!({"kind": "message", "role": "assistant", "blocks": [
            {"type": "text", "text": "Looking."},
            {"type": "tool-call", "name": "Read", "input": {"path": "a.rs"}, "callId": "call-1"},
            {"type": "tool-result", "output": "no such file", "isError": true},
            {"type": "image-ref", "path": "/tmp/x.png"}]});
        let out = messages(&item(body));
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].text, "Looking.\n\n[image]");
        assert_eq!(
            (out[1].id.as_str(), out[1].kind),
            ("i1#1", MessageKind::ToolCall)
        );
        assert_eq!(out[1].tool_name, "Read");
        assert_eq!(out[1].tool_call_id, "call-1");
        assert_eq!(
            (out[2].id.as_str(), out[2].kind),
            ("i1#2", MessageKind::ToolResult)
        );
        assert_eq!(out[2].tool_status, "failed");
    }

    #[test]
    fn a_tool_call_item_carries_its_state_and_bounded_output() {
        let body = json!({"kind": "tool-call", "name": "Bash", "input": {"command": "ls"},
            "state": "completed",
            "output": {"head": "a\nb", "byteLength": 9000, "digest": "d", "truncated": true}});
        let out = messages(&item(body));
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].tool_name, "Bash");
        assert_eq!(out[0].tool_call_id, "i1");
        assert_eq!(out[0].tool_status, "completed");
        assert_eq!(out[1].id, "i1#output");
        assert_eq!(out[1].text, "a\nb…");
        assert_eq!(out[1].tool_call_id, "i1");
        let running = json!({"kind": "tool-call", "name": "Bash", "state": "running"});
        let out = messages(&item(running));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].tool_status, "running");
        assert_eq!(out[0].text, "");
    }

    #[test]
    fn a_diff_is_a_call_and_its_patch() {
        let body = json!({"kind": "diff", "path": "src/a.rs",
            "patch": {"head": "+x", "byteLength": 2, "digest": "d", "truncated": false}});
        let out = messages(&item(body));
        assert_eq!(out[0].tool_name, "diff");
        assert_eq!(out[0].text, "src/a.rs");
        assert_eq!(out[1].id, "i1#patch");
        assert_eq!(out[1].text, "+x");
    }

    fn approval(state: &str, chosen: Value) -> Value {
        json!({"kind": "approval", "title": "Run rm -rf build?", "toolName": "Bash",
            "detail": "rm -rf build", "options": [
                {"id": "allow", "label": "Allow once", "intent": "allow_once"},
                {"id": "deny", "label": "Deny", "intent": "reject_once"}],
            "resolution": {"state": state, "selectedOptionId": chosen,
                "resolvedBy": null, "resolvedAt": null}})
    }

    #[test]
    fn a_pending_approval_names_the_item_revision_and_only_its_options() {
        let item = item(approval("pending", Value::Null));
        let prompt = prompt(&item).unwrap();
        assert!(prompt.approval);
        assert_eq!((prompt.item_id.as_str(), prompt.revision), ("i1", 3));
        assert_eq!(prompt.state, "pending");
        let question = &prompt.questions[0];
        assert_eq!(question.header, "Bash");
        assert_eq!(question.prompt, "Run rm -rf build?\n\nrm -rf build");
        assert_eq!(
            question
                .options
                .iter()
                .map(|o| o.id.as_str())
                .collect::<Vec<_>>(),
            ["allow", "deny"]
        );
        let out = messages(&item);
        assert_eq!(out[0].kind, MessageKind::Interaction);
        assert_eq!(out[0].tool_status, "running");
        assert_eq!(out[0].text, "Run rm -rf build?");
    }

    #[test]
    fn a_resolved_approval_shows_the_choice() {
        let out = messages(&item(approval("resolved", json!("deny"))));
        assert_eq!(out[0].text, "Run rm -rf build?\n→ Deny");
        assert_eq!(out[0].tool_status, "completed");
        let out = messages(&item(approval("cancelled", Value::Null)));
        assert_eq!(out[0].text, "Run rm -rf build?\n(cancelled)");
        assert_eq!(out[0].tool_status, "interrupted");
    }

    #[test]
    fn questions_keep_their_ids_and_shapes() {
        let grouped = json!({"kind": "question", "question": "Two things", "options": [],
            "questions": [
                {"id": "lang", "question": "Language?", "header": "Lang", "multiSelect": false,
                 "options": [{"id": "rs", "label": "Rust"}, {"id": "go", "label": "Go"}]},
                {"id": "tags", "question": "Tags?", "multiSelect": true,
                 "options": [{"id": "a", "label": "A"}], "freeTextQuestionId": "tags-other"}],
            "resolution": {"state": "pending", "selectedOptionId": null,
                "resolvedBy": null, "resolvedAt": null}});
        let both = prompt(&item(grouped)).unwrap();
        assert!(!both.approval);
        assert_eq!(both.questions.len(), 2);
        assert_eq!(both.questions[0].id, "lang");
        assert!(!both.questions[0].multi_select && !both.questions[0].allow_text);
        assert!(both.questions[1].multi_select && both.questions[1].allow_text);
        let single = json!({"kind": "question", "question": "Proceed?",
            "options": [{"id": "y", "label": "Yes"}],
            "resolution": {"state": "pending", "selectedOptionId": null,
                "resolvedBy": null, "resolvedAt": null}});
        let prompt = prompt(&item(single)).unwrap();
        assert_eq!(prompt.questions.len(), 1);
        assert_eq!(prompt.questions[0].id, "q1");
        assert_eq!(prompt.questions[0].prompt, "Proceed?");
    }

    #[test]
    fn status_rows_show_errors_and_hide_lifecycle_markers() {
        let error = json!({"kind": "status", "text": "The agent is not signed in.", "tone": "error",
            "failure": {"kind": "notSignedIn"}});
        let out = messages(&item(error));
        assert_eq!(
            (out[0].role, out[0].kind),
            (Role::System, MessageKind::Text)
        );
        assert_eq!(out[0].text, "The agent is not signed in.");
        let marker = json!({"kind": "status", "text": "turn",
            "turnLifecycle": {"turnId": "t", "state": "running"}});
        assert!(messages(&item(marker)).is_empty());
        let clear = json!({"kind": "status", "text": "",
            "contextClear": {"operationId": "op", "afterFence": 1, "clearedAt": 1}});
        assert_eq!(messages(&item(clear))[0].text, "Context cleared");
    }

    #[test]
    fn a_turn_is_shown_only_when_it_did_not_simply_complete() {
        let turn = |state: &str, outcome: Option<&str>| {
            let mut body = json!({"kind": "turn", "turnId": "t1", "state": state});
            if let Some(outcome) = outcome {
                body["outcome"] = json!(outcome);
            }
            messages(&item(body))
        };
        assert!(turn("running", None).is_empty());
        assert!(turn("completed", Some("success")).is_empty());
        assert!(turn("completed", Some("superseded")).is_empty());
        let failed = turn("completed", Some("failure"));
        assert_eq!(failed[0].kind, MessageKind::TurnStatus);
        assert_eq!(failed[0].tool_status, "failed");
        assert_eq!(turn("interrupted", None)[0].tool_status, "interrupted");
        assert_eq!(
            turn("completed", Some("cancellation"))[0].tool_status,
            "interrupted"
        );
        assert_eq!(turn("unverifiable", None)[0].tool_status, "");
    }

    #[test]
    fn unsettled_rows_are_marked() {
        let dir = tempfile::tempdir().unwrap();
        let db = journal(dir.path());
        add(
            &db,
            Row {
                lifecycle: Some("pending"),
                revision: 2,
                ..row("p1", 1, approval("pending", Value::Null))
            },
        );
        let item = only(&db);
        assert!(item.unsettled);
        assert_eq!(item.revision, 2);
    }

    #[test]
    fn queued_cards_come_in_queue_order_for_the_current_epoch() {
        let dir = tempfile::tempdir().unwrap();
        let db = journal(dir.path());
        let conn = Connection::open(&db).unwrap();
        let add = |epoch: &str, id: &str, state: &str, position: f64, payload: Value| {
            conn.execute(
                "INSERT INTO journal_queue_cards (session_id, epoch, message_id, revision, state,
                   position, payload_json) VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6)",
                rusqlite::params![IDLE, epoch, id, state, position, payload.to_string()],
            )
            .unwrap();
        };
        add(
            EPOCH,
            "second",
            "waiting",
            2.0,
            json!({"body": "run the tests"}),
        );
        add(
            EPOCH,
            "first",
            "returned",
            1.0,
            json!({"body": user("fix it")}),
        );
        add(EPOCH, "sent", "dispatched", 0.5, json!({"body": "gone"}));
        add("older-epoch", "old", "waiting", 0.1, json!({"body": "old"}));
        let cards = queued(&db, IDLE).unwrap();
        assert_eq!(
            cards
                .iter()
                .map(|c| (c.message_id.as_str(), c.text.as_str()))
                .collect::<Vec<_>>(),
            [("first", "fix it"), ("second", "run the tests")]
        );
    }
    #[test]
    fn waiting_names_only_unanswered_prompts_and_the_last_turn() {
        let dir = tempfile::tempdir().unwrap();
        let db = journal(dir.path());
        assert_eq!(waiting(&db, IDLE).unwrap(), Waiting::default());
        add(
            &db,
            row(
                "turn-1",
                1,
                json!({"kind": "turn", "turnId": "t1", "state": "completed"}),
            ),
        );
        add(&db, row("a1", 2, approval("resolved", json!("allow"))));
        add(
            &db,
            row(
                "turn-2",
                3,
                json!({"kind": "turn", "turnId": "t2", "state": "running"}),
            ),
        );
        add(
            &db,
            Row {
                revision: 4,
                ..row("a2", 4, approval("pending", Value::Null))
            },
        );
        add(
            &db,
            Row {
                subagent: true,
                ..row("a3", 5, approval("pending", Value::Null))
            },
        );
        let waiting = waiting(&db, IDLE).unwrap();
        assert_eq!(
            waiting
                .prompts
                .iter()
                .map(|p| (p.item_id.as_str(), p.revision))
                .collect::<Vec<_>>(),
            [("a2", 4)]
        );
        assert_eq!(
            waiting.turn,
            Some(Turn {
                id: "t2".into(),
                state: "running".into()
            })
        );
    }

    #[test]
    fn the_prefix_changes_when_a_read_row_does() {
        let dir = tempfile::tempdir().unwrap();
        let db = journal(dir.path());
        add(&db, row("m1", 1, user("one")));
        add(&db, row("m2", 2, user("two")));
        let upto = Cursor {
            sequence: 2,
            index: 0,
            ordinal: 2,
        };
        assert_eq!(prefix(&db, IDLE, EPOCH, upto).unwrap(), (2, 0));
        Connection::open(&db)
            .unwrap()
            .execute(
                "UPDATE journal_items SET revision = 5 WHERE item_id = 'm1'",
                [],
            )
            .unwrap();
        assert_eq!(prefix(&db, IDLE, EPOCH, upto).unwrap(), (2, 5));
        add(&db, row("m3", 3, user("three")));
        assert_eq!(prefix(&db, IDLE, EPOCH, upto).unwrap(), (2, 5));
    }
}
