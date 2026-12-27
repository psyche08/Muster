//! Translate live prose before rendering. Detached sessions use the same
//! provider-scoped read permission and never open, send or take over a chat.
use super::*;

const FOLLOW_LIMIT: usize = 4;
const TAIL: usize = 16;

#[derive(Default)]
pub(super) struct Live {
    pub(super) session: String,
    queued: VecDeque<(String, String)>,
    // A click while the automatic queue is busy must survive to the next
    // slot. Resolve the ID against the open page again before dispatch.
    requested: VecDeque<String>,
    follow: Option<DropGuard>,
    scanned: Option<u64>,
    visible: VecDeque<String>,
}

pub(crate) struct Event {
    id: String,
    token: CancellationToken,
    // End of stream or revoked access terminates the follow.
    data: Option<(String, String)>,
}

fn recent(messages: &[v1::AgentMessage]) -> impl Iterator<Item = &v1::AgentMessage> {
    messages
        .iter()
        .rev()
        .take_while(|m| !muster_proto::outline::starts_turn(*m))
        .filter(|m| prose(m))
        .take(TAIL)
}

pub(super) fn loaded(chat: &Chat) -> impl Iterator<Item = &v1::AgentMessage> {
    chat.visible_messages().iter().rev().flat_map(|m| {
        let records = match chat.work.get(&m.id) {
            Some(crate::state::Work::Loaded { records, .. })
                if m.kind == muster_proto::outline::KIND =>
            {
                records.as_slice()
            }
            _ => std::slice::from_ref(m),
        };
        records.iter().rev()
    })
}

#[cfg(test)]
impl Live {
    pub(super) fn queued_ids(&self) -> Vec<&str> {
        self.queued.iter().map(|(id, _)| id.as_str()).collect()
    }
    pub(super) fn asked_for(&self, message: &str) -> bool {
        self.visible.iter().any(|id| id == message)
    }
}

impl Session {
    // Streaming may turn a foreign-looking prefix into a Chinese sentence.
    // Drop older work before it can retry, annotate or enter the history.
    fn skip_output(&mut self, message: &str, source: &str) -> bool {
        if prose::needed(source, Rule::reply(self.preferences)) {
            return false;
        }
        self.dequeue(message);
        if self.active.as_ref().is_some_and(|a| a.message == message) {
            self.active = None;
        }
        self.rows.retain(|row| row.id != message);
        true
    }

    pub(super) fn enqueue_visible(&mut self, message: &str, source: &str) {
        if self
            .active
            .as_ref()
            .is_some_and(|a| a.message == message && a.source == source)
            || self
                .rows
                .iter()
                .any(|r| r.id == message && r.pair.source == source)
            || self.skip_output(message, source)
        {
            return;
        }
        // Keep visible IDs separate from the bounded event queue. Re-resolve
        // the source on dispatch so scrolling cannot resurrect stale prose.
        if !self.live.visible.iter().any(|id| id == message) {
            if self.live.visible.len() >= 256 {
                self.live.visible.pop_front();
            }
            self.live.visible.push_back(message.to_owned());
        }
        if self.live.queued.len() < TAIL * 4 {
            self.enqueue(message, source);
        }
    }

    pub(super) fn request_refresh(&mut self, message: &str) {
        self.live.queued.retain(|(id, _)| id != message);
        if !self.live.requested.iter().any(|id| id == message) {
            self.live.requested.push_back(message.to_owned());
        }
    }

    pub(super) fn dequeue(&mut self, message: &str) {
        self.live.queued.retain(|(id, _)| id != message);
        self.live.requested.retain(|id| id != message);
        self.live.visible.retain(|id| id != message);
    }

    fn enqueue(&mut self, message: &str, source: &str) {
        if let Some(active) = &self.active
            && active.message == message
        {
            if active.source == source {
                return;
            }
            if !active.manual {
                active.stale.cancel();
            }
        }
        if self
            .rows
            .iter()
            .any(|r| r.id == message && r.pair.source == source)
            || self
                .live
                .queued
                .iter()
                .any(|(id, s)| id == message && s == source)
            || self.skip_output(message, source)
            || self.live.requested.iter().any(|id| id == message)
        {
            return;
        }
        self.live.queued.retain(|(id, _)| id != message);
        if self.live.queued.len() >= TAIL * 4 {
            self.live.queued.pop_front();
        }
        self.live.queued.push_back((message.into(), source.into()));
    }
}

pub(in crate::update) fn incoming(
    state: &mut State,
    device: &str,
    target: &str,
    m: &v1::AgentMessage,
) {
    if !prose(m) || (state.embedded && !state.foreground) {
        return;
    }
    let Some(chat) = state
        .chat
        .as_ref()
        .filter(|c| c.device == device && c.session.id == target && enabled(state, c))
    else {
        return;
    };
    let host = chat_host(state).unwrap();
    let session = state.translation.session(&identity(chat), &host);
    session.live.session.clone_from(&chat.session.id);
    session.enqueue(&m.id, &m.text);
}

pub(in crate::update) fn remove(state: &mut State, device: &str, sessions: &[String]) {
    state
        .translation
        .sessions
        .retain(|s| s.host.device != device || !sessions.contains(&s.live.session));
}

pub(in crate::update) fn receive(state: &mut State, event: Event) {
    if event.token.is_cancelled() {
        return;
    }
    let Some(s) = state
        .translation
        .sessions
        .iter_mut()
        .find(|s| s.id == event.id && s.live.follow.is_some())
    else {
        return;
    };
    if let Some((id, text)) = event.data {
        s.enqueue(&id, &text);
    } else {
        s.live = Live::default();
        s.active = None;
    }
}

pub(super) fn observe(state: &mut State, ctx: &Ctx) {
    let network = state.network.as_ref().map(|n| &n.network_id);
    state
        .translation
        .sessions
        .retain(|s| s.host.network.as_ref() == network);
    if state.embedded && !state.foreground {
        for s in &mut state.translation.sessions {
            s.live = Live::default();
            s.active = None;
        }
        return;
    }
    let current = state
        .chat
        .as_ref()
        .filter(|c| state.on_path(Screen::Chat) && enabled(state, c));
    let current_id = current.map(identity);
    if let Some(chat) = current {
        let host = chat_host(state).unwrap();
        if !host.busy(state) {
            let s = state
                .translation
                .session(current_id.as_ref().unwrap(), &host);
            s.live.session.clone_from(&chat.session.id);
            // Prioritize the live turn even while browsing. A later prompt
            // must not mask earlier answers on the newly opened page.
            if chat.content_revision == 0 || s.live.scanned != Some(chat.content_revision) {
                let live = recent(&chat.messages);
                // Completed history can hold an outline stub in place of the
                // actual messages. Include already loaded prose, without
                // fetching any additional work for the translator.
                let page = loaded(chat).filter(|m| prose(m));
                let mut seen = std::collections::HashSet::new();
                for m in live
                    .chain(page)
                    .filter(|m| seen.insert(&m.id))
                    .take(TAIL * 4)
                {
                    // Catch-up must never evict a live event waiting for its
                    // first RPC. Still update snapshots already in the queue.
                    if s.live.queued.len() >= TAIL * 4
                        && !s.live.queued.iter().any(|(id, _)| id == &m.id)
                        && !s.active.as_ref().is_some_and(|a| a.message == m.id)
                    {
                        continue;
                    }
                    s.enqueue(&m.id, &m.text);
                }
                s.live.scanned = Some(chat.content_revision);
            }
        }
    }

    let mut ready = Vec::new();
    let mut followed = 0;
    for s in &mut state.translation.sessions {
        if s.live.session.is_empty() {
            continue;
        }
        let open = Some(&s.id) == current_id.as_ref();
        if !open && (state.embedded || followed >= FOLLOW_LIMIT) {
            s.live = Live::default();
            s.active = None;
            continue;
        }
        if open {
            s.live.follow = None;
        } else {
            followed += 1;
            s.live.requested.clear();
            s.live.visible.clear();
            s.live.scanned = None;
            if s.active.as_ref().is_some_and(|a| a.manual) {
                s.active = None;
            }
            if s.live.follow.is_none() {
                s.live.follow = Some(follow(ctx, &state.self_id, s));
            }
        }
        if s.active.is_none()
            && (!s.live.queued.is_empty()
                || !s.live.requested.is_empty()
                || !s.live.visible.is_empty())
        {
            ready.push((s.host.clone(), s.id.clone()));
        }
    }
    for (host, id) in ready {
        if host.busy(state) || host.translation_revision(state).is_none() {
            continue;
        }
        if let Some(session) = state
            .translation
            .sessions
            .iter_mut()
            .find(|s| s.id == id && s.host == host)
        {
            let mut manual = None;
            while let Some(message) = session.live.requested.pop_front() {
                if let Some(m) = state.chat.as_ref().and_then(|chat| {
                    chat.visible_messages()
                        .iter()
                        .find(|m| m.id == message && prose(m))
                }) {
                    manual = Some((message, m.text.clone()));
                    break;
                }
            }
            let refresh = manual.is_some();
            let next = manual.or_else(|| {
                while let Some(id) = session.live.visible.pop_front() {
                    let Some(m) = state
                        .chat
                        .as_ref()
                        .and_then(|chat| loaded(chat).find(|m| m.id == id && prose(m)))
                    else {
                        continue;
                    };
                    if !session
                        .rows
                        .iter()
                        .any(|r| r.id == id && r.pair.source == m.text)
                        && prose::needed(&m.text, Rule::reply(session.preferences))
                    {
                        session.dequeue(&id);
                        return Some((id, m.text.clone()));
                    }
                }
                None
            });
            if let Some((message, text)) = next.or_else(|| session.live.queued.pop_front()) {
                dispatch_output(state, ctx, id, message, text, refresh);
            }
        }
    }
}

fn follow(ctx: &Ctx, local: &str, s: &Session) -> DropGuard {
    let token = CancellationToken::new();
    let guard = token.clone().drop_guard();
    let backend = ctx.backend.clone();
    let tx = ctx.tx.clone();
    let local = local.to_owned();
    let host = s.host.clone();
    let target = s.live.session.clone();
    let id = s.id.clone();
    tokio::spawn(async move {
        let emit = |data| {
            tx.send(loop_message(Msg::TranslationOutput(Event {
                id: id.clone(),
                token: token.clone(),
                data,
            })))
            .is_ok()
        };
        let send = |m: &v1::AgentMessage| !prose(m) || emit(Some((m.id.clone(), m.text.clone())));
        let mut stream = None;
        let run = async {
            let Ok(client) = backend.client_for(&host.device, &local).await else {
                return;
            };
            let Ok(call) = client
                .start(Req::AgentWatch(v1::AgentWatchRequest {
                    session: target.clone(),
                    ..Default::default()
                }))
                .await
            else {
                return;
            };
            stream = Some(call);
            let initial = agents::first_watch_event(
                &backend,
                &host.device,
                &client,
                &mut stream,
                "translation watch timed out",
            )
            .await;
            if !matches!(initial, Ok(v1::event::Ev::AgentEvent(v1::AgentEvent{
                ev:Some(v1::agent_event::Ev::State(row))
            })) if row.id==target && row.provider==host.provider)
            {
                return;
            }
            // Subscribe before the bounded tail read to cover the handover gap.
            let Ok(Resp::AgentMessages(page)) = client
                .call(Req::AgentMessages(v1::AgentMessagesRequest {
                    session: target.clone(),
                    turns: 1,
                    tail: TAIL as u32,
                    ..Default::default()
                }))
                .await
            else {
                return;
            };
            if page.session != target || !recent(&page.messages).all(send) {
                return;
            }
            let Some(call) = &mut stream else { return };
            while let Some(event) = call.events.recv().await {
                let v1::event::Ev::AgentEvent(v1::AgentEvent { ev: Some(event) }) = event else {
                    continue;
                };
                match event {
                    v1::agent_event::Ev::Message(m) if !send(&m) => break,
                    v1::agent_event::Ev::Unavailable(_) => break,
                    v1::agent_event::Ev::State(row)
                        if row.id != target || row.provider != host.provider =>
                    {
                        break;
                    }
                    _ => {}
                }
            }
        };
        tokio::select! {
            _=token.cancelled()=>{},
            _=run=>{emit(None);}
        }
        if let Some(call) = stream {
            let _ = tokio::time::timeout(Duration::from_secs(1), call.cancel()).await;
        }
    });
    guard
}
