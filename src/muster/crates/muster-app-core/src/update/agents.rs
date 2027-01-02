//! Agent sessions: the list, a chat, its watch, sending and answering.

use super::*;
use crate::daemon_text::Shown;
use muster_i18n::t;

pub(super) fn capture_composer(
    state: &mut State,
    ctx: &Ctx,
    draft: app::ChatDraft,
    durable: bool,
) -> bool {
    let Some(chat) = &mut state.chat else {
        return false;
    };
    // The key is issued by Rust for the current conversation, never a path
    // supplied by the shell. Reject stale snapshots after rapid navigation.
    if draft.key != chat.draft.key || draft.revision.is_empty() {
        return false;
    }
    if draft.text.len() > 1024 * 1024 {
        state.toast(t!(agents::DRAFT_TOO_LARGE), true);
        return false;
    }
    let draft = crate::drafts::reconcile(&ctx.cache, draft);
    chat.draft = draft.clone();
    if durable {
        if let Err(error) = ctx.cache.put_durable(draft.key.clone(), &draft) {
            state.toast(t!(agents::DRAFT_NOT_SAVED, error = error), true);
            return false;
        }
    } else {
        ctx.cache.remember(draft.key.clone(), &draft);
    }
    true
}

pub(super) fn cache_key(state: &State, kind: &str, device: &str, id: &str) -> String {
    crate::cache::Cache::key(&[
        state
            .network
            .as_ref()
            .map(|n| n.network_id.as_str())
            .unwrap_or("local"),
        kind,
        device,
        id,
    ])
}

pub(super) fn history_key(state: &State, device: &str, session: &str) -> String {
    format!(
        "history-{}",
        cache_key(state, "recent-outline-v1", device, session)
    )
}

pub(crate) fn flush_chat_cache(state: &mut State, ctx: &Ctx) {
    if let Some(chat) = &mut state.chat
        && chat.cache_dirty
    {
        cache_chat(ctx, chat);
        chat.cache_dirty = false;
    }
}

pub(super) fn cache_chat(ctx: &Ctx, chat: &Chat) {
    ctx.cache.put(
        chat.cache_key.clone(),
        &v1::AgentMessagePage {
            session: chat.session.id.clone(),
            messages: chat.messages[chat
                .messages
                .len()
                .saturating_sub(crate::state::CHAT_HISTORY_PAGE)..]
                .to_vec(),
            has_more: chat.has_earlier || chat.messages.len() > crate::state::CHAT_HISTORY_PAGE,
            outline: chat.outline,
            ..Default::default()
        },
    );
}

/// Where a work record's loaded records are cached: by its span's hash, so
/// a changed span is never served from an older load.
pub(super) fn work_cache_key(cache_key: &str, work: &v1::AgentMessage) -> String {
    let hash = work
        .work
        .as_ref()
        .map(|w| hex::encode(&w.hash))
        .unwrap_or_default();
    format!(
        "{cache_key}-{}",
        crate::cache::Cache::key(&["work", &work.id, &hash])
    )
}

/// The most records one load of a turn's work brings; the group says how many
/// earlier steps of a longer span it leaves out.
const WORK_LIMIT: u32 = 2000;

/// A prompt or turn summary just arrived live, so the turn before it is
/// complete: collapse it as the daemon's outline does and keep its records as
/// that work's loaded records, so expanding it needs no round trip (ADR 0010).
fn collapse_completed_turn(chat: &mut Chat, ctx: &Ctx) {
    let end = chat.messages.len() - 1;
    let collapsed = muster_proto::outline::collapse(&mut chat.messages, end, !chat.has_earlier);
    if let Some(at) = collapsed
        .first()
        .and_then(|(work, _)| chat.messages.iter().position(|m| m.id == work.id))
    {
        chat.timeline_index.borrow_mut().invalidate(at);
    }
    for (work, records) in collapsed {
        // A window bound inside the span now names the work record.
        for bound in [&mut chat.history_start, &mut chat.history_end] {
            if bound
                .as_ref()
                .is_some_and(|id| records.iter().any(|r| &r.id == id))
            {
                *bound = Some(work.id.clone());
            }
        }
        cache_work(ctx, chat, &work, &records);
        chat.work.insert(
            work.id.clone(),
            crate::state::Work::Loaded {
                records,
                omitted: 0,
            },
        );
    }
}

fn cache_work(ctx: &Ctx, chat: &Chat, work: &v1::AgentMessage, records: &[v1::AgentMessage]) {
    ctx.cache.put(
        work_cache_key(&chat.cache_key, work),
        &v1::AgentMessagePage {
            session: chat.session.id.clone(),
            messages: records.to_vec(),
            outline: true,
            ..Default::default()
        },
    );
}

/// A live update to a record this client collapsed into loaded work. The work
/// record is rebuilt so its hash keeps matching the daemon's outline. Returns
/// whether the record was found there.
fn update_loaded_work(chat: &mut Chat, ctx: &Ctx, message: &v1::AgentMessage) -> bool {
    let Some((id, i)) = chat.work.iter().find_map(|(id, work)| match work {
        crate::state::Work::Loaded { records, .. } => records
            .iter()
            .position(|r| r.id == message.id)
            .map(|i| (id.clone(), i)),
        _ => None,
    }) else {
        return false;
    };
    let Some(crate::state::Work::Loaded { records, omitted }) = chat.work.get_mut(&id) else {
        return false;
    };
    if records[i] == *message {
        return true;
    }
    records[i] = message.clone();
    let (records, whole) = (records.clone(), *omitted == 0);
    if let Some(at) = chat.messages.iter().position(|m| m.id == id) {
        if whole {
            let work =
                muster_proto::outline::stub(&records, muster_proto::history::prefix_hash(&records));
            cache_work(ctx, chat, &work, &records);
            chat.messages[at] = work;
            chat.cache_dirty = true;
        }
        chat.timeline_index.borrow_mut().invalidate(at);
    }
    chat.content_revision = crate::state::next_content_revision();
    true
}

/// Sessions listed per device, newest first: the list refreshes every few
/// seconds while visible, and a phone does not need a device's whole history.
const AGENT_LIST_LIMIT: u32 = muster_agent::catalog::PAGE_SIZE as u32;

/// Apply the same visibility rule to cached catalogs and live peer responses.
/// Ended sessions remain history; archived sessions are hidden, and side chats
/// stay under their parent even when an older host still lists them (ADR 0007).
pub(super) fn visible_agents(mut sessions: Vec<v1::AgentSession>) -> Vec<v1::AgentSession> {
    sessions.retain(muster_agent::catalog::listed);
    sessions
}

pub(super) fn open_agents(state: &mut State, ctx: &Ctx) {
    state.go(Screen::Agents);
    load_catalog(state, ctx);
}

pub(super) fn load_catalog(state: &mut State, ctx: &Ctx) {
    let filter = if state.agents.device_id.is_empty() {
        "*".to_string()
    } else {
        state.agents.device_id.clone()
    };
    state.agents.device_id = filter.clone();
    super::catalog::restart_search(state, ctx);
    state
        .agents
        .sessions
        .retain(|s| filter == "*" || s.device_id == filter);
    state.catalog_watches.clear();
    state.agent_catalog_pending.clear();
    state.agent_catalog_pages.clear();
    state.agents_epoch += 1;
    state.dot_open_epoch += 1;
    let epoch = state.agents_epoch;
    // An offline Mac is neither asked nor shown (its cache stays on disk);
    // it is listed again once presence says it is back.
    let devices: Vec<_> = state
        .reachable_service_devices()
        .into_iter()
        .filter(|m| filter == "*" || m.device_id == filter)
        .map(|m| (m.device_id, m.name, m.is_self))
        .collect();
    state.agents_pending = devices.iter().map(|(id, _, _)| id.clone()).collect();
    state
        .agents
        .sessions
        .retain(|s| state.agents_pending.contains(&s.device_id));
    state
        .agents_errors
        .retain(|id, _| state.agents_pending.contains(id));
    state.agents.errors = state.agents_errors.values().cloned().collect();
    // A refresh every few seconds must not flip the view: loading shows
    // only while there is nothing to list yet.
    state.agents.loading = !devices.is_empty() && state.agents.sessions.is_empty();
    for (device, name, is_self) in devices {
        // Cached catalogs cannot establish current ownership or access. Wait
        // for the authenticated host snapshot before showing any saved rows.
        // Network state can arrive before DeviceInfo. Route an explicitly
        // local member through the local socket even before self_id is loaded.
        let self_id = if is_self {
            device.clone()
        } else {
            state.self_id.clone()
        };
        let visible_sessions = crate::catalog::visible_ids(
            &state.agents.sessions,
            &device,
            *state
                .agent_catalog_limits
                .get(crate::catalog::PROVIDER_LIMIT)
                .unwrap_or(&muster_agent::catalog::PAGE_SIZE),
        );
        let (watch, token) = state.new_watch();
        state.catalog_watches.insert(device.clone(), watch);
        watch_dots(
            ctx,
            epoch,
            device.clone(),
            name.clone(),
            self_id.clone(),
            token.clone(),
        );
        let host = device.clone();
        let key = cache_key(state, "agents", &device, "");
        spawn_catalog_watch(
            ctx,
            device,
            name,
            self_id,
            visible_sessions,
            Some(key),
            token,
            MAIN_LIST,
            move |update| match update {
                CatalogUpdate::Page(result) => Msg::Agents {
                    epoch,
                    device: host.clone(),
                    result,
                },
                CatalogUpdate::Unavailable(sessions) => Msg::AgentUnavailable {
                    epoch,
                    device: host.clone(),
                    sessions,
                },
            },
        );
    }
}

// Keep Dots independent so a host without ChatGPT cannot delay the main list.
fn watch_dots(
    ctx: &Ctx,
    epoch: u64,
    device: String,
    name: String,
    local: String,
    token: CancellationToken,
) {
    let backend = ctx.backend.clone();
    let tx = ctx.tx.clone();
    tokio::spawn(async move {
        let mut supported = false;
        loop {
            let request = async {
                let client = backend.client_for(&device, &local).await?;
                if !supported {
                    let Resp::DeviceInfo(info) =
                        unary(&client, Req::DeviceInfo(v1::DeviceInfoRequest {})).await?
                    else {
                        return Ok(Resp::Ack(v1::Ack {}));
                    };
                    if !info.services.iter().any(|s| s == "agent.chat.dots.v1") {
                        return Ok(Resp::Ack(v1::Ack {}));
                    }
                    supported = true;
                }
                unary(
                    &client,
                    Req::AgentList(v1::AgentListRequest {
                        provider: muster_agent::desktop_chat::DOTS_PROVIDER.into(),
                        ..Default::default()
                    }),
                )
                .await
            };
            let result = tokio::select! {
                _=token.cancelled()=>return,
                result=tokio::time::timeout(Duration::from_secs(5),request)=>result,
            };
            let unsupported = matches!(result, Ok(Ok(Resp::Ack(_))));
            let mut rows = match result {
                Ok(Ok(Resp::AgentSessions(page))) => page.sessions,
                _ => vec![],
            };
            rows.retain(|s| {
                muster_agent::desktop_chat::is_dot(s)
                    && muster_agent::desktop_chat::is_dot_home(&s.id)
            });
            for row in &mut rows {
                row.device_id = device.clone();
                row.device_name = name.clone();
            }
            if tx
                .send(loop_message(Msg::Dots {
                    epoch,
                    device: device.clone(),
                    rows,
                }))
                .is_err()
            {
                return;
            }
            if unsupported {
                return;
            }
            tokio::select! {_=token.cancelled()=>return,_=tokio::time::sleep(Duration::from_secs(20))=>{}}
        }
    });
}

/// What one catalog watch reports: a page of the host's sessions (or why
/// there is none), or the sessions the host no longer offers.
pub(crate) enum CatalogUpdate {
    Page(Result<v1::AgentSessionPage, Error>),
    Unavailable(Vec<String>),
}

/// How a catalog watch paces itself between connections.
#[derive(Clone, Copy, Debug)]
pub(super) struct Pace {
    /// Seconds to wait after an older host answered with an `AgentList`
    /// snapshot. Such a host pushes nothing, so this is its poll interval.
    pub snapshot_secs: u64,
    /// A refusal (`Unauthorized`) ends the watch after it is delivered,
    /// instead of being asked again every 15 s.
    pub stop_on_refusal: bool,
}

/// The main list's watches, which run only while it is shown.
pub(super) const MAIN_LIST: Pace = Pace {
    snapshot_secs: 3,
    stop_on_refusal: false,
};

/// One catalog watch on `device`, reconnecting with backoff until `token`
/// is cancelled. `deliver` turns each update into the message its owner
/// expects: the main list's `Msg::Agents`, or the menu bar feed's
/// `Msg::MenuCatalog` (ADR 0017), and `pace` says how often each asks
/// again. Sessions and sections are stamped with the device and its name.
#[allow(clippy::too_many_arguments)]
pub(super) fn spawn_catalog_watch<F>(
    ctx: &Ctx,
    device: String,
    name: String,
    self_id: String,
    visible_sessions: Vec<String>,
    cache_key: Option<String>,
    token: CancellationToken,
    pace: Pace,
    deliver: F,
) where
    F: Fn(CatalogUpdate) -> Msg + Send + Sync + 'static,
{
    let backend = ctx.backend.clone();
    let tx = ctx.tx.clone();
    let shell = ctx.shell.clone();
    let cache = ctx.cache.clone();
    tokio::spawn(async move {
        let stamp = |mut page: v1::AgentSessionPage| {
            for session in &mut page.sessions {
                session.device_id = device.clone();
                session.device_name = name.clone();
            }
            for section in &mut page.sections {
                section.device_id = device.clone();
                section.device_name = name.clone();
            }
            page
        };
        let mut retry = 1;
        loop {
            let mut active = None;
            let started = std::time::Instant::now();
            let report = |event: &str, rows: usize| {
                if cache_key.is_some() {
                    crate::session_diagnostics::emit(
                        shell.as_ref(),
                        serde_json::json!({
                            "record_type":"catalog_load", "event":event, "elapsed_us":started.elapsed().as_micros() as u64,
                            "target_ref":&crate::cache::Cache::key(&[&device])[..16], "rows":rows,
                        }),
                    );
                }
            };
            let attempt = async {
                let cached = cache_key.clone().map(|key| {
                    let cache = cache.clone();
                    tokio::task::spawn_blocking(move || {
                        let page = cache.get::<v1::AgentSessionPage>(&key)?;
                        let hash = muster_proto::history::catalog_digest(&page);
                        Some((hash, page))
                    })
                });
                let client = tokio::time::timeout(
                    Duration::from_secs(3),
                    backend.client_for(&device, &self_id),
                )
                .await
                .map_err(|_| Error::Unavailable("catalog connection timed out".into()))??;
                report("service_ready", 0);
                // Never stall the live request on a slow disk.
                let mut saved = match cached {
                    Some(task) => tokio::time::timeout(Duration::from_millis(3), task)
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .flatten(),
                    None => None,
                };
                active = Some(
                    client
                        .start(Req::AgentWatch(v1::AgentWatchRequest {
                            catalog_digest: saved
                                .as_ref()
                                .map(|(hash, _)| hash.clone())
                                .unwrap_or_default(),
                            diagnostic_id: String::new(),
                            session: String::new(),
                            catalog_only: true,
                            provider_pages: true,
                            limit: AGENT_LIST_LIMIT,
                            grouped: true,
                            visible_sessions: visible_sessions.clone(),
                        }))
                        .await?,
                );
                let call = active.as_mut().unwrap();
                let mut first = true;
                loop {
                    let event = if first {
                        // Same budget as a session watch: on a desktop it
                        // covers the daemon's connection to the member.
                        match tokio::time::timeout(WATCH_START, call.events.recv()).await {
                            Ok(event) => event,
                            Err(_) => {
                                backend.discard(&device, &client);
                                return Err(Error::Unavailable(
                                    "catalog snapshot timed out".into(),
                                ));
                            }
                        }
                    } else {
                        call.events.recv().await
                    };
                    let Some(event) = event else { break };
                    if let v1::event::Ev::CatalogConfirmed(digest) = &event {
                        let Some((expected, page)) = saved.take() else {
                            return Err(unexpected());
                        };
                        if !first || digest != &expected {
                            return Err(unexpected());
                        }
                        report("cache_confirmed", page.sessions.len());
                        first = false;
                        retry = 1;
                        let _ =
                            tx.send(loop_message(deliver(CatalogUpdate::Page(Ok(stamp(page))))));
                        continue;
                    }
                    if let v1::event::Ev::AgentEvent(v1::AgentEvent {
                        ev: Some(v1::agent_event::Ev::Unavailable(ref removed)),
                    }) = event
                    {
                        let _ = tx.send(loop_message(deliver(CatalogUpdate::Unavailable(
                            removed.sessions.clone(),
                        ))));
                        continue;
                    }
                    if let v1::event::Ev::AgentEvent(v1::AgentEvent {
                        ev: Some(v1::agent_event::Ev::ListChanged(mut page)),
                    }) = event
                    {
                        if first {
                            report("page_received", page.sessions.len());
                            saved = None;
                        }
                        first = false;
                        retry = 1;
                        if page.groups.is_empty() {
                            page.sessions.truncate(AGENT_LIST_LIMIT as usize);
                        }
                        let _ =
                            tx.send(loop_message(deliver(CatalogUpdate::Page(Ok(stamp(page))))));
                    }
                }
                // Surface a definitive refusal from the watch itself. Retrying
                // the equivalent snapshot cannot authorize this subscription.
                if let Err(muster_rpc::Error::Remote {
                    code: v1::error::Code::Unauthorized,
                    message,
                    text,
                }) = active.take().expect("started catalog watch").finish().await
                {
                    return Err(Error::Unauthorized(muster_agent::display_text::Text {
                        english: message,
                        named: text,
                    }));
                }
                // Older daemons may not stream catalogs. A bounded snapshot
                // remains a compatibility fallback before reconnecting.
                let snapshot = tokio::time::timeout(
                    Duration::from_secs(3),
                    unary(
                        &client,
                        Req::AgentList(v1::AgentListRequest {
                            limit: AGENT_LIST_LIMIT,
                            grouped: true,
                            ..Default::default()
                        }),
                    ),
                )
                .await
                .map_err(|_| Error::Unavailable("catalog snapshot timed out".into()))??;
                if let Resp::AgentSessions(page) = snapshot {
                    let _ = tx.send(loop_message(deliver(CatalogUpdate::Page(Ok(stamp(page))))));
                    retry = pace.snapshot_secs;
                    return Ok(());
                }
                Err(unexpected())
            };
            let result = tokio::select! {
                _ = token.cancelled() => None,
                result = attempt => Some(result),
            };
            if let Some(call) = active.take() {
                let _ = call.cancel().await;
            }
            let Some(result) = result else { break };
            if let Err(error) = result {
                report("watch_failed", 0);
                let refused = matches!(error, Error::Unauthorized(_));
                let _ = tx.send(loop_message(deliver(CatalogUpdate::Page(Err(error)))));
                if refused && pace.stop_on_refusal {
                    break;
                }
            }
            tokio::select! {
                _ = token.cancelled() => break,
                _ = tokio::time::sleep(Duration::from_secs(retry)) => {},
            }
            retry = (retry * 2).min(15);
        }
    });
}

pub(super) fn open_agent(state: &mut State, ctx: &Ctx, session_id: String) {
    let device = state.target();
    let session = state
        .agents
        .sessions
        .iter()
        .chain(state.agents_search_sessions.iter())
        .find(|s| s.id == session_id && (s.device_id.is_empty() || s.device_id == device))
        .cloned()
        .unwrap_or_else(|| v1::AgentSession {
            id: session_id.clone(),
            ..Default::default()
        });
    if muster_agent::desktop_chat::is_dot(&session) {
        state.dot_open_epoch += 1;
        let view = state.dot_open_epoch;
        let tx = ctx.tx.clone();
        let epoch = state.chat_call_epoch;
        spawn(ctx, async move {
            let result = protected_chat_call(
                tx,
                epoch,
                device.clone(),
                session.provider.clone(),
                Req::AgentChatOpen(v1::AgentChatOpenRequest {
                    provider: session.provider.clone(),
                    chat: session.id.clone(),
                    ..Default::default()
                }),
            )
            .await;
            let result = match result {
                Ok(Resp::AgentSession(mut opened))
                    if opened.id == session.id && muster_agent::desktop_chat::is_dot(&opened) =>
                {
                    opened.device_id = device.clone();
                    opened.device_name = session.device_name;
                    Ok(opened)
                }
                Err(err) => Err(err),
                _ => Err(unexpected()),
            };
            Msg::DotOpened {
                view,
                device,
                result: Box::new(result),
            }
        });
        return;
    }
    state.dot_open_epoch += 1;
    show_chat(state, ctx, device, session);
}

/// The chat screen on `session` of `device`, with a fresh watch.
pub(super) fn show_chat(state: &mut State, ctx: &Ctx, device: String, session: v1::AgentSession) {
    let entry_trace =
        crate::session_diagnostics::Trace::new(ctx.shell.clone(), &device, &session.id);
    flush_chat_cache(state, ctx);
    let session_id = session.id.clone();
    // Its failed turn is seen now: the menu bar stops counting it (ADR 0017).
    super::menu_bar::opened(state, &device, &session);
    // Desktop chats keep one draft across hosts; Agent sessions are host-local.
    let draft_host = if session.mode == "chat" { "" } else { &device };
    let draft_key = cache_key(state, "composer-draft", draft_host, &session_id);
    let draft = ctx
        .cache
        .get::<app::ChatDraft>(&draft_key)
        .unwrap_or(app::ChatDraft {
            key: draft_key,
            ..Default::default()
        });
    // A new namespace avoids synchronously decoding legacy whole-session entries.
    let key = history_key(state, &device, &session_id);
    super::terminals::detach_session_terminal(state);
    // A recording being transcribed belongs to the conversation, not to
    // this view of it: reopening the same chat keeps it (ADR 0010).
    let voice = super::voice::carried(state, &device, &session_id, &session.mode);
    // The composer's microphone needs the voice settings; ask again if the
    // runtime did not answer before (ADR 0010).
    super::voice::ensure_loaded(state, ctx);
    super::translation::refresh(state, ctx, &device, &session.provider);
    state.chat = Some(Chat {
        load_trace: None,
        content_revision: crate::state::next_content_revision(),
        cache_dirty: false,
        auto_translation: super::translation::preference(state, ctx, &device, &session),
        cache_key: key,
        device: device.clone(),
        session,
        messages: Vec::new(),
        history_start: None,
        history_end: None,
        history_browsing: false,
        timeline_index: Default::default(),
        interactions: Vec::new(),
        approval_refresh_attempted: false,
        approval_refresh_pending: false,
        has_earlier: false,
        outline: false,
        work: Default::default(),
        sending: false,
        responding_interaction: String::new(),
        response_interaction: String::new(),
        response_error: String::new(),
        response_unknown: false,
        pending_draft_id: String::new(),
        pending_turn_anchor: None,
        sent_draft_id: String::new(),
        ipc_fallback_notice: String::new(),
        unconfirmed: None,
        draft,
        loading: true,
        load_error: String::new(),
        watch: None,
        handoff: None,
        handoff_previous_revision: String::new(),
        handoff_anchor: None,
        options: None,
        options_busy: false,
        options_error: String::new(),
        options_auto: false,
        voice,
        completing: false,
        completion: None,
        completion_error: String::new(),
        side_request: None,
    });
    state
        .chat
        .as_mut()
        .expect("opened chat")
        .reconcile_history_start();
    // Worktree detail pages refer to the chat being replaced.
    while matches!(state.screen, Screen::Files | Screen::File | Screen::Git) {
        state.back();
    }
    state.files = None;
    state.file = None;
    state.git = None;
    state.go(Screen::Chat);
    super::admitted::settle(state);
    watch_agent_traced(state, ctx, device, session_id, Some(entry_trace));
    super::send_recovery::restore(state, ctx);
    super::desktop_chats::auto_options(state, ctx);
}

/// A fresh tail repairs holes in stream delivery without discarding older
/// pages. Its order is authoritative; IDs, never repeated text, deduplicate.
pub(super) fn merge_chat_tail(current: &mut Vec<v1::AgentMessage>, tail: Vec<v1::AgentMessage>) {
    if tail.is_empty() {
        return;
    }
    let ids: std::collections::HashSet<_> = tail.iter().map(|m| m.id.as_str()).collect();
    let prefix = current
        .iter()
        .position(|m| ids.contains(m.id.as_str()))
        .unwrap_or(0);
    // No overlap means an unknown gap. Show the authoritative recent tail;
    // earlier-page navigation can then recover the gap instead of hiding it.
    current.truncate(prefix);
    current.extend(tail);
}

/// Drop replayed messages through the snapshot's last queued overlap only when
/// their final overlapping revisions agree. IDs establish order, not freshness:
/// a same-ID update can beat an older snapshot across independent streams.
pub(super) fn reconcile_queued(
    queued: &mut std::collections::VecDeque<v1::event::Ev>,
    messages: &[v1::AgentMessage],
) -> bool {
    let snapshot: std::collections::HashMap<_, _> =
        messages.iter().map(|m| (m.id.as_str(), m)).collect();
    let mut latest = std::collections::HashMap::new();
    let mut has_messages = false;
    let mut through = None;
    for (i, event) in queued.iter().enumerate() {
        if let v1::event::Ev::AgentEvent(v1::AgentEvent {
            ev: Some(v1::agent_event::Ev::Message(m)),
        }) = event
        {
            has_messages = true;
            if snapshot.contains_key(m.id.as_str()) {
                through = Some(i);
                latest.insert(m.id.as_str(), m);
            }
        }
    }
    if has_messages && through.is_none() {
        return false;
    }
    if latest
        .iter()
        .any(|(id, message)| snapshot.get(id) != Some(message))
    {
        // Keep all evidence for the bounded same-subscription retry. Comparing
        // only the last revision per ID permits ordinary incremental updates.
        return false;
    }
    if let Some(through) = through {
        let mut i = 0;
        queued.retain(|event| {
            let keep = i > through
                || !matches!(
                    event,
                    v1::event::Ev::AgentEvent(v1::AgentEvent {
                        ev: Some(v1::agent_event::Ev::Message(_)),
                    })
                );
            i += 1;
            keep
        });
    }
    true
}

/// Reuse a validated cache for small deltas. A large offline gap must not
/// delay today's tail behind an unbounded forward crawl; fetch the recent tail
/// once, mark the gap explicitly, and leave older messages to pagination.
pub(super) struct ChatCatchUp {
    pub messages: Vec<v1::AgentMessage>,
    pub reset: bool,
    /// The server pages an outline (ADR 0010).
    pub outline: bool,
    latest: bool,
}
impl ChatCatchUp {
    pub fn new(messages: Vec<v1::AgentMessage>) -> Self {
        Self {
            messages,
            reset: false,
            outline: false,
            latest: false,
        }
    }
    pub fn request(&self, session: &str) -> v1::AgentMessagesRequest {
        v1::AgentMessagesRequest {
            // The latest turns, or a page of outline records after a valid
            // proof; an older server ignores `turns` and sends 50 records.
            turns: muster_proto::outline::TURNS,
            tail: 0,
            ..muster_proto::history::request(session, &self.messages)
        }
    }
    pub fn apply(&mut self, page: v1::AgentMessagePage) -> Result<Option<bool>, Error> {
        self.outline = page.outline;
        if page.has_newer {
            if self.latest || self.messages.is_empty() {
                return Err(Error::Unavailable(
                    "recent history was not a complete tail".into(),
                ));
            }
            self.latest = true;
            self.reset = true;
            self.messages.clear();
            return Ok(None);
        }
        if page.reset {
            self.reset = true;
            self.messages.clear();
        }
        merge_chat_tail(&mut self.messages, page.messages);
        Ok(Some(page.has_more))
    }
}

/// How long a watch may take to deliver its first event. On a desktop the
/// local daemon first connects to the member (up to `CONNECT_TIMEOUT`) and
/// only then forwards the call, so the budget covers both.
const WATCH_START: Duration =
    Duration::from_secs(muster_net::reconnect::CONNECT_TIMEOUT.as_secs() + 3);

async fn ended_watch(call: &mut Option<muster_rpc::Call>, fallback: &str) -> Error {
    let ended = call.take().expect("started watch");
    match tokio::time::timeout(Duration::from_secs(1), ended.finish()).await {
        Ok(Err(error)) => error.into(),
        _ => Error::Unavailable(fallback.into()),
    }
}

fn watch_retry_seconds(previous: u64, live: Duration) -> u64 {
    if live >= Duration::from_secs(30) {
        1
    } else {
        (previous * 2).clamp(1, 8)
    }
}

/// How often one unchanged watch interruption is reported at warn.
const INTERRUPTION_REPORT: Duration = Duration::from_secs(60);

/// Warn for an interruption that differs from the one last reported, or
/// that was last reported a while ago; a quick repeat is debug detail.
fn interruption_level(reported: Option<(&str, Duration)>, error: &str) -> log::Level {
    match reported {
        Some((text, since)) if text == error && since < INTERRUPTION_REPORT => log::Level::Debug,
        _ => log::Level::Warn,
    }
}

/// A watch's first event. A stream that ends first reports its final
/// response (a forwarding daemon's "offline" or "unreachable"), not a
/// generic timeout. A silent link is forgotten so the retry reconnects.
pub(super) async fn first_watch_event(
    backend: &crate::backend::Backend,
    device: &str,
    client: &Client,
    call: &mut Option<muster_rpc::Call>,
    timed_out: &str,
) -> Result<v1::event::Ev, Error> {
    let events = &mut call.as_mut().expect("started watch").events;
    match tokio::time::timeout(WATCH_START, events.recv()).await {
        Ok(Some(event)) => Ok(event),
        Ok(None) => Err(ended_watch(call, "session watch ended before initial state").await),
        Err(_) => {
            backend.discard(device, client);
            Err(Error::Unavailable(timed_out.into()))
        }
    }
}

/// Streams a session's events into the open chat until its watch ends.
pub(super) fn watch_agent(state: &mut State, ctx: &Ctx, device: String, session_id: String) {
    watch_agent_traced(state, ctx, device, session_id, None);
}
fn watch_agent_traced(
    state: &mut State,
    ctx: &Ctx,
    device: String,
    session_id: String,
    entry: Option<crate::session_diagnostics::Trace>,
) {
    let mut trace = entry.unwrap_or_else(|| {
        crate::session_diagnostics::Trace::new(ctx.shell.clone(), &device, &session_id)
    });
    flush_chat_cache(state, ctx);
    let (watch, token) = state.new_watch();
    match &mut state.chat {
        Some(chat) if chat.device == device && chat.session.id == session_id => {
            chat.load_trace = Some(trace.clone());
            chat.handoff_anchor = None;
            chat.watch = Some(watch);
            chat.approval_refresh_attempted = false;
            chat.approval_refresh_pending = false;
        }
        _ => return,
    }
    reload_work(state, ctx);
    let cache = ctx.cache.clone();
    let key = state.chat.as_ref().expect("chat watch").cache_key.clone();
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    let tx = ctx.tx.clone();
    let shell = ctx.shell.clone();
    tokio::spawn(async move {
        let entry_trace_id = trace.id().to_string();
        let mut retry = 0;
        // The interruption last reported at warn, and when.
        let mut reported: Option<(String, std::time::Instant)> = None;
        let mut attempt_index = 0u64;
        loop {
            attempt_index += 1;
            let request_id = format!("{}-{:x}", trace.id(), attempt_index);
            trace.record(
                "attempt_started",
                serde_json::json!({"attempt":attempt_index}),
            );
            let mut phase = "watch_acquire";
            let mut live_since = None;
            let mut active_call = None;
            let attempt = async {
                let client = tokio::time::timeout(
                    Duration::from_secs(3),
                    backend.client_for_observed(
                        &device,
                        &self_id,
                        Some(trace.observer(format!("watch-{attempt_index}"))),
                    ),
                )
                .await
                .map_err(|_| Error::Unavailable("session connection timed out".into()))??;
                trace.record("watch_client_ready", serde_json::json!({"attempt":attempt_index,"route":if backend.is_embedded(){"embedded"}else{"socket_proxy"}}));
                phase = "watch_first_event";
                active_call = Some(
                    client
                        .start(Req::AgentWatch(v1::AgentWatchRequest {
                            session: session_id.clone(),
                            diagnostic_id: request_id.clone(),
                            ..Default::default()
                        }))
                        .await?,
                );
                // The first State comes after server subscription. Fetch history
                // only after that barrier, while subsequent events queue here.
                let first = first_watch_event(
                    &backend,
                    &device,
                    &client,
                    &mut active_call,
                    "session watch timed out",
                )
                .await?;
                trace.record(
                    "watch_first_event",
                    serde_json::json!({"attempt":attempt_index}),
                );
                let call = active_call.as_mut().expect("started watch");
                let admitted = match &first {
                    v1::event::Ev::AgentEvent(v1::AgentEvent {
                        ev: Some(v1::agent_event::Ev::State(initial)),
                    }) if initial.id == session_id => Some(initial.provider.clone()),
                    _ => None,
                };
                if let Some(provider) = &admitted {
                    let _ = tx.send(loop_message(Msg::AgentStreamStarted {
                        token: token.clone(),
                        device: device.clone(),
                        session: session_id.clone(),
                        provider: provider.clone(),
                    }));
                }
                let mut queued = std::collections::VecDeque::new();
                let dispatch = |event, queued: &mut std::collections::VecDeque<_>| {
                    match event {
                        v1::event::Ev::AgentEvent(v1::AgentEvent { ev: Some(event) })
                            if !matches!(event, v1::agent_event::Ev::Message(_)) =>
                        {
                            // Metadata and controls must not wait behind transcript I/O.
                            let _ = tx.send(loop_message(Msg::AgentEvent {
                                token: token.clone(),
                                device: device.clone(),
                                session: session_id.clone(),
                                event: Box::new(event),
                            }));
                        }
                        event => queued.push_back(event),
                    }
                };
                dispatch(first, &mut queued);
                // History owns a separate service stream from the live watch;
                // both reuse the underlying authenticated peer connection.
                phase = "history_acquire";
                trace.record(
                    "history_acquire_started",
                    serde_json::json!({"attempt":attempt_index}),
                );
                // Drain the bounded watch while disk decoding and opening the
                // second stream. A burst must not force a new subscription.
                // Read the display cache in parallel with the history service
                // handshake. Only a matching live State can admit this cache.
                let seed = |page, preview| {
                    if let Some(provider) = &admitted {
                        let _ = tx.send(loop_message(Msg::ChatCache {
                            preview,
                            token: token.clone(),
                            device: device.clone(),
                            session: session_id.clone(),
                            provider: provider.clone(),
                            page,
                        }));
                    }
                };
                let prepare = async {
                    let local = async {
                        let page = if admitted.is_some() {
                            cache
                                .history(key.clone())
                                .await
                                .filter(|p| p.session == session_id)
                        } else {
                            None
                        };
                        if let Some(page) = &page {
                            trace.record(
                                "cache_available",
                                serde_json::json!({"messages":page.messages.len()}),
                            );
                            seed(page.clone(), false);
                        }
                        page
                    };
                    let connect = tokio::time::timeout(
                        Duration::from_secs(3),
                        backend.client_for_observed(
                            &device,
                            &self_id,
                            Some(trace.observer(format!("history-open-{attempt_index}"))),
                        ),
                    );
                    let (cached, client) = tokio::join!(local, connect);
                    let client = client.map_err(|_| {
                        Error::Unavailable("session history connection timed out".into())
                    })?;
                    Ok::<_, Error>((client?, cached))
                };
                tokio::pin!(prepare);
                let (history_client, cached) = loop {
                    tokio::select! {
                        prepared = &mut prepare => break prepared?,
                        event = call.events.recv() => match event {
                            Some(event) if queued.len() < 2048 => dispatch(event, &mut queued),
                            Some(_) => return Err(Error::Unavailable("session watch needs resynchronization".into())),
                            None => return Err(ended_watch(&mut active_call, "session watch ended during history load").await),
                        }
                    }
                };
                let mut catch_up = ChatCatchUp::new(cached.unwrap_or_default().messages);
                trace.record(
                    "history_client_ready",
                    serde_json::json!({"attempt":attempt_index}),
                );
                let mut page_index = 0u64;
                let mut retried_overlap = false;
                let mut previewed = false;
                let has_more = loop {
                    phase = "history_response";
                    page_index += 1;
                    let mut request = catch_up.request(&session_id);
                    request.allow_preview = page_index == 1 && admitted.is_some();
                    request.diagnostic_id = format!("{request_id}-b-{page_index:x}");
                    trace.record("history_requested",serde_json::json!({"attempt":attempt_index,"page":page_index,"tail":request.tail,"cached_messages":catch_up.messages.len()}));
                    let snapshot_client = history_client.clone().with_timing_observer(Some(
                        trace.observer(format!("history-{attempt_index}-{page_index}")),
                    ));
                    let snapshot = tokio::time::timeout(Duration::from_secs(15), async {
                        let allow_preview = request.allow_preview;
                        let mut reply = snapshot_client.start(Req::AgentMessages(request)).await?;
                        while let Some(event) = reply.events.recv().await {
                            if allow_preview
                                && !previewed
                                && let v1::event::Ev::AgentHistoryPreview(page) = event
                                && page.session == session_id
                                && page.outline
                                && !page.messages.is_empty()
                            {
                                trace.record(
                                    "recent_page_received",
                                    serde_json::json!({"messages":page.messages.len()}),
                                );
                                // A preview must never become part of the next
                                // proof or satisfy the live history barrier.
                                seed(page, true);
                                previewed = true;
                            }
                        }
                        Ok::<_, Error>(reply.finish().await?)
                    });
                    tokio::pin!(snapshot);
                    let response = loop {
                        tokio::select! {
                            result=&mut snapshot => break result.map_err(|_|Error::Unavailable("session history timed out".into()))??,
                            event=call.events.recv() => match event {
                                Some(event) if queued.len()<2048 => dispatch(event, &mut queued),
                                Some(_) => return Err(Error::Unavailable("session watch needs resynchronization".into())),
                                None => return Err(ended_watch(&mut active_call, "session watch ended during history load").await),
                            }
                        }
                    };
                    let Resp::AgentMessages(page) = response else {
                        return Err(unexpected());
                    };
                    trace.record("history_received",serde_json::json!({"attempt":attempt_index,"page":page_index,"messages":page.messages.len(),"reset":page.reset,"has_newer":page.has_newer}));
                    if let Some(has_more) = catch_up.apply(page)? {
                        if reconcile_queued(&mut queued, &catch_up.messages) {
                            break has_more;
                        }
                        // A newly appended event can beat an older snapshot
                        // across the independent streams. Keep its subscription
                        // and queue for one more snapshot so their overlap can
                        // establish order, instead of repeating the same race
                        // on a brand-new subscription during sustained output.
                        if retried_overlap {
                            return Err(Error::Unavailable(
                                "session history needs another catch-up".into(),
                            ));
                        }
                        trace.record(
                            "reconcile_retry",
                            serde_json::json!({"attempt":attempt_index,"page":page_index}),
                        );
                        retried_overlap = true;
                    }
                };
                drop(history_client);
                let ChatCatchUp {
                    messages,
                    reset,
                    outline,
                    ..
                } = catch_up;
                trace.record("history_reconciled",serde_json::json!({"attempt":attempt_index,"messages":messages.len(),"queued_events":queued.len()}));
                let _ = tx.send(loop_message(Msg::Chat {
                    token: token.clone(),
                    device: device.clone(),
                    session: session_id.clone(),
                    earlier: false,
                    // A bounded preview can begin partway through a turn.
                    // Never keep its prefix in the reconciled history.
                    reset: reset || previewed,
                    outline,
                    result: Ok((messages, has_more)),
                }));
                phase = "live_watch";
                live_since = Some(tokio::time::Instant::now());
                let mut next = queued.pop_front();
                loop {
                    if let Some(v1::event::Ev::AgentEvent(v1::AgentEvent { ev: Some(event) })) =
                        next
                    {
                        let _ = tx.send(loop_message(Msg::AgentEvent {
                            token: token.clone(),
                            device: device.clone(),
                            session: session_id.clone(),
                            event: Box::new(event),
                        }));
                    }
                    next = match queued.pop_front() {
                        Some(event) => Some(event),
                        None => call.events.recv().await,
                    };
                    if next.is_none() {
                        break;
                    }
                }
                Err::<(), Error>(ended_watch(&mut active_call, "session watch ended").await)
            };
            tokio::select! {
                _ = token.cancelled() => { trace.record("cancelled",serde_json::json!({"attempt":attempt_index})); },
                result = attempt => {
                    if let Err(error) = result {
                        retry = watch_retry_seconds(retry, live_since.map(|start| start.elapsed()).unwrap_or_default());
                        trace.record("attempt_failed",serde_json::json!({"attempt":attempt_index,"phase":phase,"retry_delay_ms":retry*1000,"error_category":match &error { Error::Invalid(_)=>"invalid",Error::Unauthorized(_)=>"unauthorized",Error::Rpc(_)=>"remote",Error::Busy(_)=>"busy",Error::Unavailable(_)=>"unavailable" }}));
                        let text = error.to_string();
                        let now = std::time::Instant::now();
                        let level = interruption_level(reported.as_ref().map(|(text, at)| (text.as_str(), now.saturating_duration_since(*at))), &text);
                        log::log!(level, "session live updates interrupted; retrying in {retry}s: {text}");
                        if level == log::Level::Warn {
                            reported = Some((text, now));
                        }
                        let _ = tx.send(loop_message(Msg::Chat {
                            token: token.clone(), device: device.clone(), session: session_id.clone(),
                            earlier: false, reset: false, outline: false, result: Err(error),
                        }));
                    }
                }
            }
            if let Some(call) = active_call {
                let _ = tokio::time::timeout(Duration::from_secs(1), call.cancel()).await;
            }
            if token.is_cancelled() {
                return;
            }
            // Publish fresh readiness during backoff, not only after the next
            // snapshot. The old trace's native acknowledgements stay stale.
            let previous_trace_id = trace.id().to_string();
            trace = crate::session_diagnostics::Trace::new(shell.clone(), &device, &session_id);
            trace.record(
                "retry_of",
                serde_json::json!({
                    "entry_trace_id": entry_trace_id,
                    "previous_trace_id": previous_trace_id,
                }),
            );
            let _ = tx.send(loop_message(Msg::AgentLoadStarted {
                token: token.clone(),
                device: device.clone(),
                session: session_id.clone(),
                trace: trace.clone(),
            }));
            tokio::select! {
                _ = token.cancelled() => return,
                _ = tokio::time::sleep(Duration::from_secs(retry)) => {}
            }
        }
    });
}

/// The open chat's device and session, or a toast.
pub(super) fn chat_target(state: &mut State) -> Option<(String, String)> {
    let target = state.chat_target();
    if target.is_none() {
        state.toast(t!(agents::OPEN_SESSION_FIRST), true);
    }
    target
}

pub(super) fn intent_open_agents(state: &mut State, ctx: &Ctx, o: app::OpenAgents) {
    let next = if o.device_id.is_empty() {
        state.target()
    } else {
        o.device_id.clone()
    };
    if next != state.agents.device_id {
        state.agent_catalog_limits.clear();
        state.agent_catalog_pending.clear();
    }
    state.agents.device_id = if o.device_id.is_empty() {
        state.target()
    } else {
        o.device_id
    };
    if state.agents.device_id != "*" {
        state.selected = state.agents.device_id.clone();
    }
    open_agents(state, ctx);
}

pub(super) fn related_agent(
    state: &State,
    device: &str,
    id: &str,
) -> Option<(String, v1::AgentSession)> {
    let chat = state.chat.as_ref()?;
    if !device.is_empty() && device != chat.device {
        return None;
    }
    let session = chat
        .session
        .subagents
        .iter()
        .chain(chat.session.subsessions.iter())
        .find(|s| s.id == id)
        .cloned()
        .or_else(|| {
            (!chat.session.parent_session_id.is_empty() && chat.session.parent_session_id == id)
                .then(|| {
                    state
                        .agents
                        .sessions
                        .iter()
                        .find(|s| s.id == id && s.device_id == chat.device)
                        .cloned()
                        .unwrap_or_else(|| v1::AgentSession {
                            id: id.into(),
                            read_only: true,
                            ..Default::default()
                        })
                })
        })?;
    Some((chat.device.clone(), session))
}

pub(super) fn intent_open_agent(state: &mut State, ctx: &Ctx, o: app::OpenAgent) {
    // Only Rust-projected relationships on the currently viewed device can
    // navigate outside the normal catalog. A child never selects another Mac.
    if let Some((device, session)) = related_agent(state, &o.device_id, &o.session) {
        show_chat(state, ctx, device, session);
        return;
    }
    if !o.device_id.is_empty() {
        if !state
            .agents
            .sessions
            .iter()
            .chain(state.agents_search_sessions.iter())
            .any(|s| s.id == o.session && s.device_id == o.device_id)
        {
            state.toast(t!(agents::SESSION_NOT_LISTED), true);
            return;
        }
        state.selected = o.device_id;
    }
    open_agent(state, ctx, o.session);
}

pub(super) fn intent_agent_send(state: &mut State, ctx: &Ctx, s: app::AgentSend) {
    send_prepared(state, ctx, s, None);
}

pub(super) fn send_prepared(
    state: &mut State,
    ctx: &Ctx,
    mut s: app::AgentSend,
    english: Option<String>,
) {
    // Only an ended side chat or an archive refuses; an ordinary session
    // whose process exited is resumed by the host (ADR 0007), unless that
    // host is older and still refuses it.
    if let Some(reason) = state.chat.as_ref().and_then(|c| {
        muster_agent::side_chat::read_only_reason(&c.session)
            .map(str::to_owned)
            .or_else(|| crate::render::exited_on_older_host(state, &c.session))
    }) {
        state.toast(reason, true);
        return;
    }
    let child = state
        .chat
        .as_ref()
        .is_some_and(|c| muster_agent::side_chat::is_child(&c.session.id));
    if let Some(question) =
        muster_agent::side_chat::command(&s.text).or_else(|| child.then_some(s.text.as_str()))
    {
        if !s.attachments.is_empty() || !s.release_unconfirmed.is_empty() {
            state.toast(t!(agents::SIDE_CHAT_TEXT_ONLY), true);
            return;
        }
        let draft = state
            .chat
            .as_ref()
            .filter(|c| c.draft.text == s.text)
            .map(|c| c.draft.clone());
        super::side_chat::action(
            state,
            ctx,
            if child {
                v1::agent_side_question_request::Action::Ask
            } else {
                v1::agent_side_question_request::Action::Create
            },
            question,
            &s.draft_id,
            draft,
        );
        return;
    }
    let op_id = state.op_id();
    let mut diagnostic = crate::send_diagnostics::Trace::new(
        ctx.shell.clone(),
        "send",
        state
            .chat
            .as_ref()
            .map(|c| c.device.as_str())
            .unwrap_or_default(),
        &Req::AgentSend(v1::AgentSendRequest {
            op_id: op_id.clone(),
            ..Default::default()
        }),
    );
    diagnostic.stage("validation");
    if state.chat.as_ref().is_some_and(|c| c.sending) {
        diagnostic.rejection("already_sending");
        return;
    }
    if english.is_none()
        && state.chat.as_ref().is_some_and(|c| {
            !c.session.read_only && (c.session.mode != "chat" || s.attachments.is_empty())
        })
        && muster_proto::attachments::validate(&s.text, &s.attachments).is_ok()
        && super::translation::intercept(state, ctx, &s)
    {
        return;
    }
    match super::send_recovery::release_for_send(state, ctx, &s.release_unconfirmed) {
        Ok(token) => s.release_unconfirmed = token,
        Err(error) => {
            diagnostic.rejection("stale_or_busy_release");
            state.toast(error.shown(), true);
            return;
        }
    }
    if state.chat.as_ref().is_some_and(|c| c.session.read_only) {
        state.toast(t!(agents::SUBAGENT_READ_ONLY), true);
        diagnostic.rejection("read_only");
        return;
    }
    let translated = english.is_some();
    let outgoing = english.unwrap_or_else(|| s.text.clone());
    if let Err(error) = muster_proto::attachments::validate(&outgoing, &s.attachments) {
        state.toast(error, true);
        diagnostic.rejection("invalid_input");
        return;
    }
    if state
        .chat
        .as_ref()
        .is_some_and(|c| c.session.mode == "chat" && !s.attachments.is_empty())
    {
        state.toast(t!(agents::DESKTOP_CHAT_TEXT_ONLY), true);
        diagnostic.rejection("attachments_unsupported");
        return;
    }
    let Some(chat) = &mut state.chat else {
        diagnostic.rejection("no_conversation");
        return;
    };
    let (device, session) = (chat.device.clone(), chat.session.id.clone());
    let tag = format!("{}:{}", op_id, s.draft_id);
    let request = v1::AgentSendRequest {
        attachments: s.attachments,
        op_id,
        session,
        text: outgoing,
        release_unconfirmed: s.release_unconfirmed,
    };
    if let Err(error) = super::send_recovery::prepare(state, ctx, &device, &request, &tag, &s.text)
    {
        state.toast(error.shown(), true);
        return;
    }
    let chat = state.chat.as_mut().expect("checked");
    chat.sending = true;
    chat.pending_draft_id = tag.clone();
    chat.pending_turn_anchor = super::admitted::anchor(chat);
    if chat.draft.text == s.text {
        state.pending_drafts.insert(tag, chat.draft.clone());
    }
    // Retry/ignore releases only the explicitly dismissed host latch.
    // Local pending presentation is separate from provider delivery evidence.
    if !request.release_unconfirmed.is_empty() {
        super::admitted::release(state);
    }
    let caption = muster_agent::attachments::caption(&request.text, &request.attachments);
    super::admitted::admit(state, &request.op_id, &caption);
    if translated {
        super::translation::admitted(state, &s.text, &request.text);
    }
    diagnostic.event("validated");
    op_request(state, ctx, "send", device, Req::AgentSend(request));
}

pub(super) fn intent_agent_respond(state: &mut State, ctx: &Ctx, r: app::AgentRespond) {
    if state.chat.as_ref().is_some_and(|c| c.session.read_only) {
        state.toast(t!(agents::SUBAGENT_READ_ONLY), true);
        return;
    }
    let Some(chat) = &mut state.chat else { return };
    if !chat.responding_interaction.is_empty() || state.presence.is_some() {
        return;
    }
    if chat.response_unknown {
        return;
    }
    let Some(interaction) = chat.interactions.iter().find(|i| i.id == r.interaction) else {
        return;
    };
    chat.response_interaction = r.interaction.clone();
    if interaction.kind == "question" {
        if let Err(error) = muster_agent::questions::validate(interaction, &r.answers) {
            chat.response_error = error.shown();
            return;
        }
    } else if !interaction.options.contains(&r.option) || !r.answers.is_empty() {
        chat.response_error = t!(agents::OPTION_NOT_OFFERED);
        return;
    }
    chat.responding_interaction = r.interaction.clone();
    chat.response_error.clear();
    let session = chat.session.id.clone();
    let device = chat.device.clone();
    let op_id = state.op_id();
    op_request(
        state,
        ctx,
        "respond",
        device,
        Req::AgentRespond(v1::AgentRespondRequest {
            op_id,
            interaction: r.interaction,
            session,
            option: r.option,
            answer: r.answer,
            answers: r.answers,
        }),
    );
}

pub(super) fn intent_agent_interrupt(state: &mut State, ctx: &Ctx) {
    if state.chat.as_ref().is_some_and(|c| c.session.read_only) {
        state.toast(t!(agents::SUBAGENT_READ_ONLY), true);
        return;
    }
    let Some(chat) = &state.chat else { return };
    let (device, session) = (chat.device.clone(), chat.session.id.clone());
    let op_id = state.op_id();
    op_request(
        state,
        ctx,
        "interrupt",
        device,
        Req::AgentInterrupt(v1::AgentInterruptRequest { op_id, session }),
    );
}

pub(super) fn intent_agent_load_earlier(state: &mut State, ctx: &Ctx, load: app::AgentLoadEarlier) {
    let Some(chat) = &mut state.chat else { return };
    if chat.loading {
        return;
    }
    if load.latest || load.newer {
        chat.advance_history(load.latest);
        return;
    }
    let anchor = chat.handoff_anchor.clone();
    if anchor.is_none() && chat.reveal_history(load.all) && (!load.all || !chat.has_earlier) {
        return;
    }
    if !chat.has_earlier {
        return;
    }
    let Some(first) = chat.messages.first() else {
        return;
    };
    chat.loading = true;
    let (device, session, before) = (
        chat.device.clone(),
        chat.session.id.clone(),
        first.id.clone(),
    );
    let Some(watch) = &chat.watch else { return };
    let token = watch.token.clone();
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    let cache = ctx.cache.clone();
    let cache_key = chat.cache_key.clone();
    spawn(ctx, async move {
        let result = async {
            let client = backend.client_for(&device, &self_id).await?;
            let mut cursor = before;
            let mut chunks = Vec::new();
            loop {
                if token.is_cancelled() {
                    return Err(Error::Unavailable("history loading cancelled".into()));
                }
                let key = format!(
                    "{cache_key}-{}",
                    crate::cache::Cache::key(&["page", &cursor])
                );
                let cached = cache.history(key.clone()).await.unwrap_or_default();
                let cached_messages = cached.messages;
                let mut request = muster_proto::history::request(&session, &cached_messages);
                request.tail = crate::state::CHAT_HISTORY_PAGE as u32;
                request.turns = muster_proto::outline::TURNS;
                request.before_id = cursor.clone();
                let fetch = |request| async {
                    match tokio::time::timeout(
                        Duration::from_secs(8),
                        unary(&client, Req::AgentMessages(request)),
                    )
                    .await
                    .map_err(|_| Error::Unavailable("history loading timed out".into()))??
                    {
                        Resp::AgentMessages(page) => Ok(page),
                        _ => Err(unexpected()),
                    }
                };
                let mut page = fetch(request).await?;
                if !cached_messages.is_empty() {
                    if page.reset
                        || page.has_newer
                        || page.messages.iter().any(|m| m.id == cursor)
                        || page.messages.first().map(|m| &m.id)
                            != cached_messages.last().map(|m| &m.id)
                    {
                        // An older peer can ignore the upper bound on a proof.
                        // A changed generation also falls back to a plain page.
                        page = fetch(v1::AgentMessagesRequest {
                            session: session.clone(),
                            tail: crate::state::CHAT_HISTORY_PAGE as u32,
                            turns: muster_proto::outline::TURNS,
                            before_id: cursor.clone(),
                            ..Default::default()
                        })
                        .await?;
                    } else {
                        let mut validated = cached_messages;
                        merge_chat_tail(&mut validated, page.messages);
                        if validated.len() > crate::state::CHAT_HISTORY_PAGE {
                            validated.drain(..validated.len() - crate::state::CHAT_HISTORY_PAGE);
                            page.has_more = true;
                        }
                        page.messages = validated;
                    }
                }
                if page.reset {
                    return Err(Error::Unavailable(t!(agents::HISTORY_CHANGED).into()));
                }
                cache.put_while(key, &page, || !token.is_cancelled());
                let next = page.messages.first().map(|m| m.id.clone());
                // A remote marker must never cause an unbounded history
                // read. Stop on the matching page or at eight older pages.
                let reached = anchor.as_ref().is_some_and(|id| {
                    chunks.len() >= 7 || page.messages.iter().any(|m| m.id == *id)
                });
                chunks.push(page.messages);
                if reached || !load.all || !page.has_more {
                    return Ok((
                        chunks.into_iter().rev().flatten().collect(),
                        page.has_more,
                        page.outline,
                    ));
                }
                let Some(next) = next.filter(|next| next != &cursor) else {
                    return Err(Error::Unavailable("history cursor did not advance".into()));
                };
                cursor = next;
            }
        }
        .await;
        Msg::Chat {
            token,
            device,
            session,
            earlier: true,
            reset: false,
            outline: result.as_ref().is_ok_and(|(_, _, outline)| *outline),
            result: result.map(|(messages, has_more, _)| (messages, has_more)),
        }
    });
}

/// Expanding a Worked group whose work is not loaded: serve it from the disk
/// cache, else from the Mac, verified against the work record's hash.
/// Asks again for the steps whose answer went with the previous watch. Their
/// groups are still open and would show that they load for good.
fn reload_work(state: &mut State, ctx: &Ctx) {
    let Some(chat) = &mut state.chat else { return };
    let mut lost = std::collections::HashSet::new();
    chat.work.retain(|id, work| {
        let loading = *work == crate::state::Work::Loading;
        if loading {
            lost.insert(id.clone());
        }
        !loading
    });
    let blocks: Vec<_> = chat
        .messages
        .iter()
        .filter(|m| lost.contains(&m.id))
        .filter_map(|m| m.work.as_ref().map(muster_proto::outline::group_id))
        .collect();
    for block in blocks {
        intent_agent_load_work(state, ctx, &block);
    }
}

pub(super) fn intent_agent_load_work(state: &mut State, ctx: &Ctx, block: &str) {
    let Some(chat) = &mut state.chat else { return };
    let Some(work) = chat
        .messages
        .iter()
        .find(|m| {
            m.work
                .as_ref()
                .is_some_and(|w| muster_proto::outline::group_id(w) == block)
        })
        .cloned()
    else {
        return;
    };
    if matches!(
        chat.work.get(&work.id),
        Some(crate::state::Work::Loading | crate::state::Work::Loaded { .. })
    ) {
        return;
    }
    chat.work
        .insert(work.id.clone(), crate::state::Work::Loading);
    if let Some(at) = chat.messages.iter().position(|m| m.id == work.id) {
        chat.timeline_index.borrow_mut().invalidate(at);
    }
    chat.content_revision = crate::state::next_content_revision();
    let token = chat
        .watch
        .as_ref()
        .map(|watch| watch.token.clone())
        .unwrap_or_default();
    let (device, session) = (chat.device.clone(), chat.session.id.clone());
    let key = work_cache_key(&chat.cache_key, &work);
    let span = work.work.clone().unwrap_or_default();
    let self_id = state.self_id.clone();
    let backend = ctx.backend.clone();
    let cache = ctx.cache.clone();
    spawn(ctx, async move {
        let result = async {
            let omitted =
                |page: &v1::AgentMessagePage| span.count.saturating_sub(page.messages.len() as u32);
            if let Some(page) = cache
                .history(key.clone())
                .await
                .filter(|page| !page.messages.is_empty())
            {
                return Ok((omitted(&page), page.messages));
            }
            let client = backend.client_for(&device, &self_id).await?;
            let request = v1::AgentMessagesRequest {
                session: session.clone(),
                work_id: work.id.clone(),
                work_hash: span.hash.clone(),
                tail: WORK_LIMIT,
                ..Default::default()
            };
            let Resp::AgentMessages(page) = tokio::time::timeout(
                Duration::from_secs(15),
                unary(&client, Req::AgentMessages(request)),
            )
            .await
            .map_err(|_| Error::Unavailable("loading this turn's steps timed out".into()))??
            else {
                return Err(unexpected());
            };
            let changed = || Error::Unavailable(t!(agents::TURN_CHANGED).into());
            if page.reset
                || !page.outline
                || page.messages.is_empty()
                || (!page.has_more
                    && muster_proto::history::prefix_hash(&page.messages) != span.hash)
            {
                return Err(changed());
            }
            cache.put_while(key, &page, || !token.is_cancelled());
            Ok((omitted(&page), page.messages))
        }
        .await;
        Msg::ChatWork {
            token,
            device,
            session,
            work: work.id,
            result: result.map(|(omitted, records)| (records, omitted)),
        }
    });
}

pub(super) fn msg_chat_work(
    state: &mut State,
    token: CancellationToken,
    device: &str,
    session: &str,
    work: String,
    result: Result<(Vec<v1::AgentMessage>, u32), Error>,
) {
    if token.is_cancelled() {
        return;
    }
    let failure = result
        .as_ref()
        .err()
        .map(|error| chat_failure(state, device, error));
    let Some(chat) = &mut state.chat else { return };
    if chat.device != device
        || chat.session.id != session
        || chat.work.get(&work) != Some(&crate::state::Work::Loading)
    {
        return;
    }
    if let Some(at) = chat.messages.iter().position(|m| m.id == work) {
        chat.timeline_index.borrow_mut().invalidate(at);
    }
    let loaded = match result {
        Ok((records, omitted)) => crate::state::Work::Loaded { records, omitted },
        Err(_) => crate::state::Work::Failed(failure.unwrap_or_default()),
    };
    chat.work.insert(work, loaded);
    chat.content_revision = crate::state::next_content_revision();
}

pub(super) fn msg_agents(
    state: &mut State,
    ctx: &Ctx,
    epoch: u64,
    device: String,
    result: Result<v1::AgentSessionPage, Error>,
) {
    if epoch != state.agents_epoch {
        return;
    }
    state.agents_pending.remove(&device);
    state.agents.loading &= !state.agents_pending.is_empty();
    // A late answer from a Mac that has gone offline since must not bring
    // its sessions back, nor overwrite its cache.
    match result {
        _ if state.offline(&device) => {
            state.agents_errors.remove(&device);
        }
        Ok(page) => {
            state.agents_errors.remove(&device);
            ctx.cache
                .put(cache_key(state, "agents", &device, ""), &page);
            state.agent_catalog_groups.retain(|g| g.device_id != device);
            state
                .agent_catalog_groups
                .extend(page.groups.into_iter().map(|mut g| {
                    g.device_id = device.clone();
                    g
                }));
            // An older host still lists side chats: let them refresh the open
            // chat and its sub-sessions before the list drops them.
            let mut sessions = page.sessions;
            sessions.retain(|s| !s.archived);
            for fresh in &sessions {
                for result in &mut state.agents_search_sessions {
                    crate::catalog::reconcile_session(result, fresh, true);
                }
                if let Some(chat) = &mut state.chat {
                    crate::catalog::reconcile_session(&mut chat.session, fresh, true);
                    for child in chat
                        .session
                        .subagents
                        .iter_mut()
                        .chain(chat.session.subsessions.iter_mut())
                    {
                        crate::catalog::reconcile_session(child, fresh, true);
                    }
                }
            }
            let sessions = visible_agents(sessions);
            state
                .agents
                .native_sections
                .retain(|s| s.device_id != device);
            state
                .agents
                .native_sections
                .extend(page.sections.into_iter().map(|mut s| {
                    s.device_id = device.clone();
                    if s.device_name.is_empty() {
                        s.device_name = sessions
                            .first()
                            .map(|s| s.device_name.clone())
                            .unwrap_or_else(|| device.clone());
                    }
                    s
                }));
            // Catalog notices from older peers describe optional native metadata.
            // Keep them silent; transport and mutation failures have separate paths.

            state
                .agents
                .sessions
                .retain(|s| s.device_id != device || muster_agent::desktop_chat::is_dot(s));
            state.agents.sessions.extend(
                sessions
                    .into_iter()
                    .filter(|s| !muster_agent::desktop_chat::is_dot(s)),
            );
            state.agents.sessions.sort_by(|a, b| {
                b.updated_unix
                    .cmp(&a.updated_unix)
                    .then_with(|| a.device_id.cmp(&b.device_id))
                    .then_with(|| a.id.cmp(&b.id))
            });
        }
        Err(error) if super::catalog::no_agent_service(&error) => {
            state.agents_errors.remove(&device);
        }
        Err(error) => {
            let notice = super::catalog::failure_notice(state, &device, &error);
            state.agents_errors.insert(device, notice);
        }
    }
    if state.agents_pending.is_empty() {
        state.agents.errors = state.agents_errors.values().cloned().collect();
    }
}

pub(super) fn msg_chat_cache(
    state: &mut State,
    token: CancellationToken,
    device: &str,
    session: &str,
    page: v1::AgentMessagePage,
    preview: bool,
) {
    if token.is_cancelled() {
        return;
    }
    if let Some(chat) = &mut state.chat
        && chat.device == device
        && chat.session.id == session
        && (chat.messages.is_empty()
            || (preview
                && chat.loading
                && !chat.history_browsing
                && !chat.cache_dirty
                && page.messages.last().is_some_and(|newest| {
                    chat.messages.last().is_some_and(|older| {
                        newest.ts_unix >= older.ts_unix
                            && newest != older
                            && older.kind != "turn_summary"
                    })
                })))
        && !chat
            .load_trace
            .as_ref()
            .is_some_and(|trace| trace.history_ready())
    {
        if let Some(trace) = &chat.load_trace {
            trace.record(
                if preview {
                    "recent_page_applied"
                } else {
                    "cache_applied"
                },
                serde_json::json!({"messages":page.messages.len()}),
            );
        }
        chat.messages = page.messages;
        chat.has_earlier = page.has_more;
        chat.outline = page.outline;
        chat.reconcile_history_start();
        chat.content_revision = crate::state::next_content_revision();
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn msg_chat(
    state: &mut State,
    token: CancellationToken,
    device: String,
    session: String,
    earlier: bool,
    reset: bool,
    outline: bool,
    result: Result<(Vec<v1::AgentMessage>, bool), Error>,
) {
    if token.is_cancelled() {
        return;
    }
    let failure = result
        .as_ref()
        .err()
        .map(|error| chat_failure(state, &device, error));
    let park = !earlier && result.is_err() && state.offline(&device);
    let Some(chat) = &mut state.chat else { return };
    if chat.device != device || chat.session.id != session {
        return;
    }
    chat.loading = false;
    match result {
        Ok((messages, has_more)) => {
            chat.cache_dirty = true;
            chat.content_revision = crate::state::next_content_revision();
            chat.load_error.clear();
            if earlier {
                let messages_ids: std::collections::HashSet<_> =
                    messages.iter().map(|m| m.id.clone()).collect();
                let end = chat.history_end_id();
                let mut merged = messages;
                merged.extend(
                    chat.messages
                        .drain(..)
                        .filter(|m| !messages_ids.contains(&m.id)),
                );
                chat.messages = merged;
                if chat.handoff_anchor.is_none() {
                    chat.show_earlier(end);
                }
                chat.has_earlier = has_more;
            } else {
                // Earlier pages may finish while catch-up is in flight.
                // Keep that prefix only when the server validated history.
                let prefix = if reset {
                    None
                } else {
                    messages
                        .first()
                        .and_then(|first| chat.messages.iter().position(|m| m.id == first.id))
                };
                if prefix.is_some_and(|i| i > 0) {
                    merge_chat_tail(&mut chat.messages, messages);
                } else {
                    chat.messages = messages;
                    chat.has_earlier = has_more;
                }
            }
            if !earlier {
                chat.outline = outline;
            }
            if reset {
                chat.history_start = None;
                chat.history_end = None;
                chat.history_browsing = false;
                chat.work.clear();
            } else {
                let held: std::collections::HashSet<_> = chat
                    .messages
                    .iter()
                    .filter(|m| m.kind == muster_proto::outline::KIND)
                    .map(|m| m.id.as_str())
                    .collect();
                chat.work.retain(|id, _| held.contains(id.as_str()));
            }
            chat.timeline_index.borrow_mut().invalidate(0);
            chat.reconcile_history_start();
            if !earlier && let Some(trace) = &chat.load_trace {
                trace.history_applied();
                trace.record(
                    "history_applied",
                    serde_json::json!({"messages":chat.messages.len(),"reset":reset}),
                );
            }
        }
        Err(_) => {
            // A failed live subscription and an explicit offline verdict
            // together are enough to park this worker. Keep the chat and
            // its draft. Presence return and foreground both rewatch.
            if park {
                token.cancel();
            }
            let failure = failure.unwrap_or_default();
            chat.load_error = if earlier {
                t!(agents::RETRY_EARLIER, failure = failure)
            } else {
                t!(agents::RECONNECTING, failure = failure)
            };
        }
    }
    if earlier && let Some(anchor) = chat.handoff_anchor.take() {
        if chat.restore_reading_page(&anchor) {
            state.toast(t!(agents::HANDOFF_RECEIVED), false);
        } else {
            state.toast(t!(agents::HANDOFF_MISSING_PAGE), true);
        }
    }
    super::admitted::settle(state);
}

/// A chat failure as shown: a member the daemon reports offline is named
/// as such, and a forwarding daemon's error names the device, not its id.
pub(super) fn chat_failure(state: &State, device: &str, error: &Error) -> String {
    let name = state
        .network
        .as_ref()
        .and_then(|n| n.members.iter().find(|m| m.device_id == device))
        .map(|m| m.name.as_str())
        .filter(|name| !name.is_empty());
    let text = error.to_string();
    match name {
        Some(name) if state.offline(device) => t!(agents::MEMBER_OFFLINE, name = name),
        Some(name) if !device.is_empty() => text.replace(device, name),
        _ => text,
    }
}

/// The open chat's member came back: a watch waiting out its retry delay
/// reconnects now instead.
pub(super) fn rewatch_returned_member(state: &mut State, ctx: &Ctx, returned: &[String]) {
    let waiting = state
        .chat
        .as_ref()
        .is_some_and(|chat| !chat.load_error.is_empty() && returned.contains(&chat.device));
    if waiting
        && (state.foreground || !state.embedded)
        && state.on_path(Screen::Chat)
        && let Some((device, session)) = state.chat_target()
    {
        watch_agent(state, ctx, device, session);
    }
}

pub(super) fn msg_agent_load_started(
    state: &mut State,
    token: CancellationToken,
    device: &str,
    session: &str,
    trace: crate::session_diagnostics::Trace,
) {
    if !token.is_cancelled()
        && let Some(chat) = &mut state.chat
        && chat.device == device
        && chat.session.id == session
    {
        chat.load_trace = Some(trace);
    }
}

pub(super) fn msg_agent_stream_started(
    state: &mut State,
    token: CancellationToken,
    device: &str,
    session: &str,
    provider: &str,
) {
    if token.is_cancelled() {
        return;
    }
    let Some(chat) = &mut state.chat else { return };
    if chat.device != device || chat.session.id != session || chat.session.provider != provider {
        return;
    }
    // This drops stale display handles; it does not assert command completion
    // or reset an outstanding/unknown response receipt.
    chat.interactions.retain(|i| i.kind == "queued_message");
    chat.approval_refresh_attempted = false;
    chat.approval_refresh_pending = false;
}

pub(super) fn remove_unavailable(state: &mut State, ctx: &Ctx, device: &str, sessions: &[String]) {
    fn retain(rows: &mut Vec<v1::AgentSession>, device: &str, ids: &[String]) {
        rows.retain_mut(|row| {
            if (row.device_id.is_empty() || row.device_id == device) && ids.contains(&row.id) {
                return false;
            }
            retain(&mut row.subagents, device, ids);
            retain(&mut row.subsessions, device, ids);
            true
        });
    }
    translation::output::remove(state, device, sessions);
    retain(&mut state.agents.sessions, device, sessions);
    retain(&mut state.agents_search_sessions, device, sessions);
    state.agents_search_epoch = state.agents_search_epoch.wrapping_add(1);
    state.agents_search = None;
    state.agents_search_cursors.clear();
    state
        .agent_catalog_pages
        .retain(|(host, _, _)| host != device);
    state
        .agent_catalog_groups
        .retain(|group| group.device_id != device);

    if state
        .chat
        .as_ref()
        .is_some_and(|chat| chat.device == device && sessions.contains(&chat.session.id))
    {
        if let Some(mut chat) = state.chat.take() {
            chat.cache_dirty = false;
            if let Some(watch) = chat.watch.take() {
                watch.token.cancel();
            }
        }
        state.go(Screen::Agents);
        state.toast(t!(agents::LEFT_AGENTS), false);
    }
    for id in sessions {
        ctx.cache.remove(&cache_key(state, "messages", device, id));
        ctx.cache.remove_history(&history_key(state, device, id));
    }
    ctx.cache.remove(&cache_key(state, "agents", device, ""));
    // Cancel old page/search deliveries and acquire a fresh filtered catalog.
    // A response queued before the ownership event cannot restore removed rows.
    load_catalog(state, ctx);
}

pub(super) fn msg_agent_event(
    state: &mut State,
    ctx: &Ctx,
    token: CancellationToken,
    device: String,
    session: String,
    event: v1::agent_event::Ev,
) {
    if token.is_cancelled() {
        return;
    }
    if let v1::agent_event::Ev::Unavailable(removed) = &event {
        remove_unavailable(state, ctx, &device, &removed.sessions);
        return;
    }
    // Capture the event before outline compaction can hide the prose.
    if let v1::agent_event::Ev::Message(message) = &event {
        translation::output::incoming(state, &device, &session, message);
    }
    let foreground = state.foreground;
    let Some(chat) = &mut state.chat else { return };
    if chat.device != device || chat.session.id != session {
        return;
    }
    let mut notify = None;
    let mut messages_changed = false;
    match event {
        v1::agent_event::Ev::Message(m) => {
            // Desktop chat replies grow under the same id.
            if let Some(index) = chat.messages.iter().position(|x| x.id == m.id) {
                if chat.messages[index] != m {
                    chat.timeline_index.borrow_mut().invalidate(index);
                    chat.messages[index] = m;
                    messages_changed = true;
                }
            } else if chat.outline && update_loaded_work(chat, ctx, &m) {
            } else {
                let boundary = chat.outline
                    && (muster_proto::outline::starts_turn(&m)
                        || muster_proto::outline::ends_turn(&m));
                chat.messages.push(m);
                messages_changed = true;
                if boundary {
                    collapse_completed_turn(chat, ctx);
                }
            }
            if messages_changed {
                chat.reconcile_history_start();
                chat.content_revision = crate::state::next_content_revision();
            }
        }
        v1::agent_event::Ev::State(mut s) => {
            if s.id != session
                || (!chat.session.provider.is_empty() && s.provider != chat.session.provider)
            {
                return;
            }
            s.device_id = device.clone();
            s.device_name = chat.session.device_name.clone();
            for child in s.subagents.iter_mut().chain(s.subsessions.iter_mut()) {
                child.device_id = device.clone();
                child.device_name = s.device_name.clone();
            }
            for listed in state
                .agents
                .sessions
                .iter_mut()
                .chain(state.agents_search_sessions.iter_mut())
            {
                if listed.device_id == device
                    && listed.provider == s.provider
                    && listed.id == session
                {
                    crate::catalog::reconcile_session(listed, &s, false);
                }
            }
            super::approval_cards::episode_boundary(chat, &s.state);
            if s.state != "waiting_approval" && s.provider != "claude" {
                // Question lifetime is tied to a provider result, not
                // transient process/AX activity (including locked use).
                chat.interactions
                    .retain(|i| matches!(i.kind.as_str(), "question" | "queued_message"));
            }
            chat.session = s;
        }
        v1::agent_event::Ev::InteractionResolved(id) => {
            chat.interactions.retain(|i| i.id != id);
            if chat.responding_interaction == id && !id.starts_with("queued:") {
                chat.responding_interaction.clear();
            }
            if chat.response_interaction == id && !id.starts_with("queued:") {
                chat.response_unknown = false;
                chat.response_error.clear();
            }
        }
        v1::agent_event::Ev::Interaction(i) => {
            if let Some(known) = chat.interactions.iter_mut().find(|x| x.id == i.id) {
                // A partial provider reply updates the remaining questions
                // without resolving the entire interaction or its draft.
                if known.optional && !i.optional {
                    notify = Some(i.id.clone());
                }
                *known = i;
            } else {
                if !i.optional {
                    notify = Some(i.id.clone());
                }
                chat.interactions.push(i);
            }
        }
        v1::agent_event::Ev::Unavailable(_) => unreachable!("handled before borrowing chat"),
        v1::agent_event::Ev::ListChanged(page) => {
            if let Some(s) = page.sessions.into_iter().find(|s| s.id == session) {
                super::approval_cards::episode_boundary(chat, &s.state);
                chat.session = s;
            }
        }
    }
    if messages_changed {
        chat.cache_dirty = true;
    }
    super::approval_cards::schedule(state, ctx, token);
    // A new message or queue row can account for a send this client made.
    super::admitted::settle(state);
    // The first snapshot names the provider the options depend on.
    super::desktop_chats::auto_options(state, ctx);
    if let Some(id) = notify
        && !crate::desktop_alerts::question(state, ctx, &id)
        && !foreground
    {
        let Some(chat) = &state.chat else { return };
        let title = chat.session.title.clone();
        let Some(item) = chat.interactions.iter().find(|item| item.id == id) else {
            return;
        };
        let body = item.prompt.clone();
        effect(
            state,
            ctx,
            EffectKind::Other,
            app::effect::Ef::Notify(app::Notify {
                title,
                body,
                session,
            }),
        );
    }
}

pub(super) fn msg_watch_ended(
    state: &mut State,
    what: &'static str,
    device: String,
    session: String,
    error: Option<String>,
) {
    match what {
        "agent" => {
            if let Some(chat) = &mut state.chat
                && chat.device == device
                && chat.session.id == session
            {
                chat.watch = None;
                if let Some(error) = error {
                    state.toast(t!(agents::LIVE_UPDATES_STOPPED, error = error), true);
                }
            }
        }
        _ => {
            if let Some(terminal) = &mut state.terminal
                && terminal.device == device
                && terminal.session == session
            {
                terminal.ended = true;
                terminal.status = error.unwrap_or_else(|| "detached".into());
            }
        }
    }
}

#[cfg(test)]
mod catalog_cache_regressions {
    use super::*;
    #[tokio::test]
    async fn catalog_read_notices_are_silent_but_transport_errors_remain_visible() {
        let (socket, _peer) = tokio::io::duplex(1024);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let dir = tempfile::tempdir().unwrap();
        let ctx = Ctx {
            shell: Arc::new(crate::send_diagnostics::tests::Capture::default()),
            cache: Arc::new(crate::cache::Cache::new(dir.path().into())),
            backend: Arc::new(crate::backend::Backend::Socket {
                path: dir.path().into(),
                local: muster_rpc::Client::new(socket),
            }),
            tx,
        };
        let mut state = State::new(false, Some("host".into()));
        let epoch = state.agents_epoch;
        for _ in 0..3 {
            msg_agents(
                &mut state,
                &ctx,
                epoch,
                "host".into(),
                Ok(v1::AgentSessionPage {
                    notice: "Native Pin, Section and Project metadata unavailable".into(),
                    sessions: vec![v1::AgentSession {
                        id: "session".into(),
                        provider: "claude".into(),
                        section_id: "native-id".into(),
                        pinned: true,
                        ..Default::default()
                    }],
                    sections: vec![v1::AgentSection {
                        id: "native-id".into(),
                        title: "Example group".into(),
                        ..Default::default()
                    }],
                    ..Default::default()
                }),
            );
            assert!(state.agents.errors.is_empty());
            assert!(state.agents_errors.is_empty());
            assert_eq!(state.agents.native_sections[0].title, "Example group");
            assert!(state.agents.sessions[0].pinned);
        }
        msg_agents(
            &mut state,
            &ctx,
            epoch,
            "host".into(),
            Err(Error::Unavailable("device disconnected".into())),
        );
        assert!(
            state
                .agents
                .errors
                .iter()
                .any(|e| e.contains("device disconnected"))
        );
    }

    #[tokio::test]
    async fn ownership_removal_drops_open_history_and_pending_cache_writes() {
        let (socket, _peer) = tokio::io::duplex(1024);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let dir = tempfile::tempdir().unwrap();
        let ctx = Ctx {
            shell: Arc::new(crate::send_diagnostics::tests::Capture::default()),
            cache: Arc::new(crate::cache::Cache::new(dir.path().into())),
            backend: Arc::new(crate::backend::Backend::Socket {
                path: dir.path().into(),
                local: Client::new(socket),
            }),
            tx,
        };
        let mut state = State::new(false, Some("host".into()));
        let key = history_key(&state, "host", "task-session");
        let child = work_cache_key(&key, &v1::AgentMessage::default());
        let message = v1::AgentMessage {
            text: "synthetic task content".into(),
            ..Default::default()
        };
        ctx.cache.put(
            key.clone(),
            &v1::AgentMessagePage {
                messages: vec![message.clone()],
                ..Default::default()
            },
        );
        ctx.cache
            .put(child.clone(), &v1::AgentMessagePage::default());
        ctx.cache
            .put("history-unrelated".into(), &v1::AgentMessagePage::default());
        state.chat = Some(Chat {
            device: "host".into(),
            session: v1::AgentSession {
                id: "task-session".into(),
                ..Default::default()
            },
            messages: vec![message],
            cache_key: key.clone(),
            cache_dirty: true,
            ..Default::default()
        });
        state
            .agents_search_sessions
            .push(state.chat.as_ref().unwrap().session.clone());
        let previous_epoch = state.agents_epoch;
        remove_unavailable(&mut state, &ctx, "host", &["task-session".into()]);
        assert!(state.chat.is_none() && state.agents_search_sessions.is_empty());
        assert!(state.agents_epoch > previous_epoch);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(ctx.cache.get::<v1::AgentMessagePage>(&child).is_none());
        assert!(!dir.path().join(&child).exists());
        assert!(
            ctx.cache
                .get::<v1::AgentMessagePage>("history-unrelated")
                .is_some()
        );
        assert!(ctx.cache.get::<v1::AgentMessagePage>(&key).is_none());
        assert!(
            !dir.path().join(&key).exists(),
            "the old pending write cannot resurrect content"
        );
    }
}

#[cfg(test)]
mod watch_retry_tests {
    use super::*;

    #[test]
    fn short_subscriptions_back_off_until_a_stable_watch_ends() {
        let mut delay = 0;
        for expected in [1, 2, 4, 8, 8] {
            delay = watch_retry_seconds(delay, Duration::from_secs(2));
            assert_eq!(delay, expected);
        }
        assert_eq!(watch_retry_seconds(delay, Duration::from_secs(30)), 1);
    }

    #[test]
    fn an_unchanged_interruption_warns_once_per_report_interval() {
        let ended = "session watch ended";
        assert_eq!(interruption_level(None, ended), log::Level::Warn);
        assert_eq!(
            interruption_level(Some((ended, Duration::from_secs(8))), ended),
            log::Level::Debug
        );
        assert_eq!(
            interruption_level(Some((ended, INTERRUPTION_REPORT)), ended),
            log::Level::Warn
        );
        assert_eq!(
            interruption_level(
                Some((ended, Duration::from_secs(1))),
                "refused by local policy"
            ),
            log::Level::Warn
        );
    }
}
