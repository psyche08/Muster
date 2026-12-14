//! Read-only calls on the same launch used for operations.
use super::*;
use crate::{
    app_rpc,
    model::{Message, SessionMeta},
    viewer::Discovered,
};
use std::io;

fn invalid() -> io::Error {
    io::Error::other("Orca RPC session changed or unavailable")
}

fn item(v: &Value) -> Option<journal::Item> {
    if v["hidden"] == true || v["agentId"].as_str().is_some_and(|s| !s.is_empty()) {
        return None;
    }
    let body = &v["body"];
    Some(journal::Item {
        id: v["itemId"]
            .as_str()
            .or_else(|| v["id"].as_str())?
            .to_owned(),
        revision: v["revision"].as_i64()?,
        at: journal::Cursor {
            sequence: v["sequence"].as_i64()?,
            index: v["sequenceIndex"].as_i64().unwrap_or(0),
            ordinal: v["ordinal"].as_i64().unwrap_or(0),
        },
        observed_ms: v["observedAt"].as_i64().unwrap_or_default(),
        unsettled: matches!(body["state"].as_str(), Some("running" | "pending")),
        body: body.clone(),
    })
}

fn view(page: &Value, state: SessionState) -> View {
    let mut prompts = vec![];
    let mut turn = None;
    for row in page["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(item)
    {
        prompts.extend(journal::prompt(&row).filter(|p| p.state == "pending"));
        if row.body["kind"] == "turn"
            && let Some(id) = row.body["turnId"].as_str()
        {
            turn = Some(Turn {
                id: id.into(),
                state: row.body["state"].as_str().unwrap_or_default().into(),
            });
        }
    }
    let state = if prompts.is_empty() {
        state
    } else {
        SessionState::WaitingApproval
    };
    View {
        state,
        prompts,
        turn,
    }
}

fn call(link: &rpc::Link, request: Request) -> io::Result<Value> {
    link.call(&Launch(link.process()), &request, TIMEOUT)
        .map_err(|_| invalid())
}

fn page(link: &rpc::Link, id: &str, request: Request) -> io::Result<Value> {
    let mut reply = call(link, request)?;
    let page = reply["page"].take();
    if reply["ok"] != true
        || page["sessionId"].as_str().is_some_and(|s| s != id)
        || !page["items"].is_array()
    {
        return Err(invalid());
    }
    Ok(page)
}

fn transcript(
    id: &str,
    mut fetch: impl FnMut(Request) -> io::Result<Value>,
) -> io::Result<Vec<Message>> {
    let mut request = Request::history_tail(id, 200).map_err(|_| invalid())?;
    let mut pages = vec![];
    let mut epoch = None;
    let mut visited = std::collections::HashSet::new();
    for _ in 0..128 {
        let page = fetch(request)?;
        let rows = page["items"].as_array().ok_or_else(invalid)?;
        if let Some(actual) = page["epoch"]
            .as_str()
            .or_else(|| page["cursor"]["epoch"].as_str())
        {
            if epoch.as_deref().is_some_and(|expected| expected != actual) {
                return Err(invalid());
            }
            epoch = Some(actual.to_owned());
        }
        if rows
            .iter()
            .any(|v| v["sessionId"].as_str().is_some_and(|s| s != id))
        {
            return Err(invalid());
        }
        let items: Vec<_> = rows
            .iter()
            .filter_map(item)
            .flat_map(|row| journal::messages(&row))
            .collect();
        pages.push(items);
        if page["hasOlder"] == false {
            return Ok(pages.into_iter().rev().flatten().collect());
        }
        let cursor = &page["window"]["nextCursor"];
        let current = cursor["epoch"].as_str().ok_or_else(invalid)?;
        if epoch.as_deref().is_some_and(|e| e != current) || !visited.insert(cursor.to_string()) {
            return Err(invalid());
        }
        epoch = Some(current.to_owned());
        request = Request::history_before(id, cursor).map_err(|_| invalid())?;
    }
    Err(invalid())
}

fn row(v: &Value, launch: &str) -> Option<Discovered> {
    if v["kind"] != "chat" || v["hostId"].as_str().is_some_and(|h| h != "local") {
        return None;
    }
    let id = terminal::bare(v["orcaSessionId"].as_str()?);
    if !rpc::valid_session_id(id) {
        return None;
    }
    let ms = v["updatedAt"].as_u64()?;
    let mut row = app_rpc::row(
        super::super::PROVIDER,
        id.into(),
        launch,
        SessionMeta {
            title: v["title"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(id)
                .into(),
            cwd: v["cwd"].as_str().unwrap_or_default().into(),
            updated_unix: ms / 1000,
            archived: false,
            state: terminal::state_of(v["state"].as_str().unwrap_or_default()),
        },
        ms,
    );
    row.launch = match v["agent"].as_str() {
        Some("codex") => "orca-codex",
        Some("claude" | "claude-agent-teams") => "orca-claude",
        Some("dsh") => "orca-dsh",
        Some("orca" | "orca-agent") => "orca-agent",
        _ => "",
    };
    row.muster_archivable = true;
    Some(row)
}

impl Bridge {
    pub(super) fn load(
        &self,
        link: &rpc::Link,
        snapshot: &mut Snapshot,
    ) -> io::Result<(Vec<Discovered>, Value)> {
        let result = call(link, Request::agent_list(None).map_err(|_| invalid())?)?;
        let process = link.process();
        let launch = format!("{}:{}:{}", process.pid, process.start, link.runtime_id());
        let rows: Vec<_> = result["agents"]
            .as_array()
            .ok_or_else(invalid)?
            .iter()
            .filter_map(|v| row(v, &launch))
            .collect();
        snapshot.catalog = true;
        for row in &rows {
            let state = row.meta.state;
            if state == SessionState::Idle {
                continue;
            }
            let value = Request::history_tail(&row.id, 200)
                .ok()
                .and_then(|request| page(link, &row.id, request).ok());
            snapshot.views.insert(
                row.id.clone(),
                match value {
                    Some(value) => view(&value, state),
                    None => View {
                        state: SessionState::Unknown,
                        prompts: vec![],
                        turn: None,
                    },
                },
            );
        }
        Ok((rows, result))
    }

    pub(super) fn publish(
        self: &Arc<Self>,
        agent: &AgentService,
        rows: Vec<Discovered>,
        status: &Status,
    ) {
        let at = match status {
            Status::Live(link, _) => Some(Serving::of(link)),
            _ => None,
        };
        let bridge = self.clone();
        agent.publish_app(
            super::super::PROVIDER,
            rows,
            Arc::new(move |id| {
                let at = at.as_ref().ok_or_else(invalid)?;
                transcript(id, |request| {
                    let (link, _) = bridge.live(bridge.leave(), at).ok_or_else(invalid)?;
                    page(&link, id, request)
                })
            }),
            None,
        );
    }

    pub(crate) fn cards(
        &self,
        id: &str,
    ) -> Result<Vec<(journal::QueuedCard, crate::queue::QueuedMessage)>, Error> {
        let at = self.serving()?;
        let (link, _) = self
            .live(self.leave(), &at)
            .ok_or_else(|| Error::Io(invalid().to_string()))?;
        let tail =
            page(&link, id, Request::history_tail(id, 1)?).map_err(|e| Error::Io(e.to_string()))?;
        let cards = tail["queuedMessages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| {
                let state = v["state"].as_str()?;
                if !matches!(state, "waiting" | "returned") {
                    return None;
                }
                Some(journal::QueuedCard {
                    message_id: v["messageId"].as_str()?.into(),
                    revision: v["revision"].as_i64()?,
                    state: state.into(),
                    text: journal::card_text(v),
                })
            })
            .collect();
        Ok(source::queue_rows(cards, id, true))
    }
}
