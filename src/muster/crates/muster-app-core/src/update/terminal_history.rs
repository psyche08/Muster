//! Read-only scrollback for the current attach. Keep one bounded snapshot
//! here. A live frame should never copy the entire scrollback into a view.
use super::*;
use crate::state::{Watch, next_content_revision};
use app::{
    TerminalHistoryView as View, terminal_history_action::Action, terminal_history_view::Row,
};

const ROWS: usize = 2_000;
const BYTES: usize = 1024 * 1024;
const PAGE: usize = 64;
const PAGE_BYTES: usize = 32 * 1024;

#[derive(Default)]
pub(crate) struct History {
    token: u64,
    review: Option<Review>,
}

enum Review {
    Loading { _watch: Watch, query: String },
    Failed { error: String, query: String },
    Ready(Snapshot),
}

#[derive(Default)]
struct Snapshot {
    lines: Vec<String>,
    limited: bool,
    query: String,
    hits: Vec<usize>,
    pages: Vec<usize>,
    page: usize,
}

impl Snapshot {
    fn new(lines: Vec<v1::TerminalLine>, query: String) -> Self {
        let mut s = Self {
            limited: lines.len() > ROWS,
            ..Default::default()
        };
        let mut remaining = BYTES;
        for line in lines.into_iter().rev().take(ROWS) {
            // Preserve complete UTF-8 scalars and prevent terminal controls
            // from being copied as executable escape sequences.
            let mut text = line.text;
            if text.len() > PAGE_BYTES {
                let mut end = PAGE_BYTES;
                while !text.is_char_boundary(end) {
                    end -= 1;
                }
                text.truncate(end);
                s.limited = true;
            }
            text.retain(|c| !c.is_control() || c == '\t');
            if text.len() > remaining {
                s.limited = true;
                break;
            }
            remaining -= text.len();
            // The original allocation can be much larger than the clipped line.
            text.shrink_to_fit();
            s.lines.push(text);
        }
        s.lines.reverse();
        s.search(query);
        s
    }

    fn search(&mut self, query: String) {
        self.query = query;
        let needle = self.query.to_lowercase();
        self.hits.clear();
        self.pages.clear();
        let mut size = 0;
        for (i, line) in self.lines.iter().enumerate() {
            if !needle.is_empty() && !line.to_lowercase().contains(&needle) {
                continue;
            }
            let n = self.hits.len();
            if self.pages.last().is_none_or(|start| n - start >= PAGE)
                || size + line.len() > PAGE_BYTES
            {
                self.pages.push(n);
                size = 0;
            }
            size += line.len();
            self.hits.push(i);
        }
        self.page = if self.query.is_empty() {
            self.pages.len().saturating_sub(1)
        } else {
            0
        };
    }

    fn view(&self) -> View {
        let start = self.pages.get(self.page).copied().unwrap_or_default();
        let end = self
            .pages
            .get(self.page + 1)
            .copied()
            .unwrap_or(self.hits.len());
        View {
            total: self.lines.len() as u32,
            limited: self.limited,
            query: self.query.clone(),
            matches: self.hits.len() as u32,
            offset: start as u32,
            rows: self.hits[start..end]
                .iter()
                .map(|&i| Row {
                    number: i as u32 + 1,
                    text: self.lines[i].clone(),
                })
                .collect(),
            can_previous: self.page > 0,
            can_next: self.page + 1 < self.pages.len(),
            ..Default::default()
        }
    }
}

impl History {
    pub(super) fn attached(&mut self) {
        if self.token == 0 {
            self.token = next_content_revision();
        }
    }
    pub(crate) fn open(&self) -> bool {
        self.review.is_some()
    }

    fn replace(&mut self, next: Option<Review>) {
        self.token = next_content_revision();
        self.review = next;
    }

    pub(crate) fn view(&self) -> Option<View> {
        Some(match self.review.as_ref()? {
            Review::Loading { query, .. } => View {
                loading: true,
                query: query.clone(),
                ..Default::default()
            },
            Review::Failed { error, query } => View {
                error: error.clone(),
                query: query.clone(),
                ..Default::default()
            },
            Review::Ready(s) => s.view(),
        })
    }
}

// The token identifies this view, never an authority to read a named device.
// The underlying local or paired RPC applies the normal terminal policy.
pub(crate) fn token(state: &State) -> u64 {
    if state.foreground
        && (state.screen == Screen::Terminal
            || (state.screen == Screen::Chat
                && state.session_terminal.active
                && !state.session_terminal.busy))
        && let Some(t) = state.terminal.as_ref().filter(|t| !t.ended)
    {
        return t.history.token;
    }
    0
}

pub(crate) fn release_hidden(state: &mut State) {
    if token(state) == 0
        && let Some(t) = state.terminal.as_mut()
        && t.history.open()
    {
        t.history.replace(None);
    }
}

pub(super) fn action(state: &mut State, ctx: &Ctx, a: app::TerminalHistoryAction) {
    if a.token == 0 || a.token != token(state) {
        return;
    }
    let Some(t) = state.terminal.as_mut() else {
        return;
    };
    let history = &mut t.history;
    let cmd = a.action();
    match cmd {
        Action::Close if history.open() => history.replace(None),
        Action::Open if !history.open() && t.paste_review.is_none() => {
            load(state, ctx, String::new())
        }
        Action::Refresh => {
            let query = match &history.review {
                Some(Review::Ready(s)) => s.query.clone(),
                Some(Review::Failed { query, .. }) => query.clone(),
                _ => return,
            };
            load(state, ctx, query)
        }
        _ => {
            let Some(Review::Ready(s)) = &mut history.review else {
                return;
            };
            let last = s.pages.len().saturating_sub(1);
            match cmd {
                Action::Search if a.query.len() <= 1024 => s.search(a.query),
                Action::Search => state.toast(t!(sessions::SEARCH_TOO_LONG), true),
                Action::First => s.page = 0,
                Action::Previous => s.page = s.page.saturating_sub(1),
                Action::Next => s.page = (s.page + 1).min(last),
                Action::Last => s.page = last,
                _ => {}
            }
        }
    }
}

fn load(state: &mut State, ctx: &Ctx, query: String) {
    let (watch, cancel) = state.new_watch();
    let self_id = state.self_id.clone();
    let Some(t) = state.terminal.as_mut() else {
        return;
    };
    let count = ROWS + 1;
    if let TerminalKind::Ssh { grid, .. } = &t.kind {
        t.history.replace(Some(Review::Ready(Snapshot::new(
            grid.history(count),
            query,
        ))));
        return;
    }
    let device = t.device.clone();
    let session = t.session.clone();
    t.history.replace(Some(Review::Loading {
        _watch: watch,
        query,
    }));
    let token = t.history.token;
    let backend = ctx.backend.clone();
    let tx = ctx.tx.clone();
    tokio::spawn(async move {
        let request = async {
            let client = backend.client_for(&device, &self_id).await?;
            match unary(
                &client,
                Req::TerminalHistory(v1::TerminalHistoryRequest {
                    session,
                    lines: count as u32,
                }),
            )
            .await?
            {
                Resp::TerminalLines(v) => Ok(v.lines),
                _ => Err(unexpected()),
            }
        };
        let result = tokio::select! {
            biased;
            _=cancel.cancelled()=>return,
            answer=tokio::time::timeout(Duration::from_secs(12),request)=>answer.unwrap_or_else(|_|
                Err(Error::Unavailable(t!(terminals::CONNECTION_TIMED_OUT).into()))),
        };
        let _ = tx.send(loop_message(Msg::TerminalHistory { token, result }));
    });
}

pub(super) fn finish(
    state: &mut State,
    request: u64,
    result: Result<Vec<v1::TerminalLine>, Error>,
) {
    if request != 0
        && token(state) == request
        && let Some(t) = state.terminal.as_mut()
        && let Some(Review::Loading { query, .. }) = &mut t.history.review
    {
        let query = std::mem::take(query);
        t.history.review = Some(match result {
            Ok(lines) => Review::Ready(Snapshot::new(lines, query)),
            Err(error) => Review::Failed {
                error: error.shown(),
                query,
            },
        });
    }
}

#[cfg(test)]
mod tests;
