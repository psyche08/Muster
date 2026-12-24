//! Debounced cancellable per-host searches, separate from the live catalog.
use super::*;
use crate::daemon_text::Shown;
use muster_i18n::t;
pub(super) fn intent(state: &mut State, ctx: &Ctx, a: app::AgentCatalogAction) {
    use app::agent_catalog_action::Kind;
    match Kind::try_from(a.kind) {
        Ok(Kind::Search) => {
            if a.value.len() > 1024 {
                state.toast(t!(sessions::SEARCH_TOO_LONG), true);
                return;
            }
            state.agents.query = a.value;
            restart_search(state, ctx);
        }
        Ok(Kind::SearchMore) if !state.agents.searching && state.agents.search_has_more => {
            start_search(state, ctx, true)
        }
        Ok(Kind::LoadMore) => load_more(state, ctx, a.value),
        Ok(Kind::ToggleSection | Kind::ToggleFamily) => {
            let sections = crate::catalog::project(state, &state.agents.sessions);
            let expanded = if a.kind == Kind::ToggleSection as i32 {
                sections
                    .iter()
                    .find(|g| g.key == a.value)
                    .map(|g| g.expanded)
            } else {
                sections
                    .iter()
                    .flat_map(|g| &g.rows)
                    .find(|r| r.key == a.value && r.expandable)
                    .map(|r| r.expanded)
            };
            if let Some(expanded) = expanded {
                if state.agent_disclosures.len() > 4096 {
                    state.agent_disclosures.clear();
                }
                state.agent_disclosures.insert(a.value, !expanded);
            }
        }
        _ => {}
    }
}
fn load_more(state: &mut State, ctx: &Ctx, display: String) {
    use muster_agent::catalog::{PAGE_SIZE, display_key};
    if state.agent_catalog_pending.values().any(|n| *n > 0) {
        return;
    }
    let projected = crate::catalog::project(
        state,
        if state.agents.query.trim().is_empty() {
            &state.agents.sessions
        } else {
            &state.agents_search_sessions
        },
    );
    if !projected.iter().any(|g| g.key == display && g.has_more) {
        return;
    }
    let budget = if state.agents.query.trim().is_empty() {
        crate::catalog::PROVIDER_LIMIT.to_string()
    } else {
        display.clone()
    };
    let current = *state
        .agent_catalog_limits
        .get(&budget)
        .unwrap_or(&PAGE_SIZE);
    state
        .agent_catalog_limits
        .insert(budget, current + PAGE_SIZE);
    if !state.agents.query.trim().is_empty() {
        if state.agents.search_has_more && !state.agents.searching {
            start_search(state, ctx, true);
        }
        return;
    }
    let groups: Vec<_> = state
        .agent_catalog_groups
        .iter()
        .filter(|g| {
            (g.kind == "provider" || display_key(g) == display)
                && !g.next_cursor.is_empty()
                && !state.offline(&g.device_id)
        })
        .cloned()
        .collect();
    state
        .agent_catalog_pending
        .insert(display.clone(), groups.len());
    let epoch = state.agents_epoch;
    for group in groups {
        let device = group.device_id.clone();
        let display = display.clone();
        let backend = ctx.backend.clone();
        let tx = ctx.tx.clone();
        let self_id = state.self_id.clone();
        let name = state
            .agents
            .sessions
            .iter()
            .find(|s| s.device_id == device)
            .map(|s| s.device_name.clone())
            .unwrap_or_else(|| device.clone());
        tokio::spawn(async move {
            let run = async {
                let client = backend.client_for(&device, &self_id).await?;
                let response = client
                    .call(Req::AgentList(v1::AgentListRequest {
                        grouped: true,
                        provider_pages: group.kind == "provider",
                        group_key: group.key.clone(),
                        group_cursor: group.next_cursor.clone(),
                        limit: PAGE_SIZE as u32,
                        ..Default::default()
                    }))
                    .await?;
                let Resp::AgentSessions(mut page) = response else {
                    return Err(Error::Unavailable(t!(sessions::UNEXPECTED_PAGE).into()));
                };
                if page.groups.len() != 1 || page.groups[0].key != group.key {
                    return Err(Error::Unavailable(
                        t!(sessions::GROUP_PAGES_UNSUPPORTED).into(),
                    ));
                }
                for s in &mut page.sessions {
                    s.device_id = device.clone();
                    s.device_name = name.clone();
                }
                Ok(page)
            };
            let result = tokio::time::timeout(Duration::from_secs(10), run)
                .await
                .unwrap_or_else(|_| {
                    Err(Error::Unavailable(
                        t!(sessions::GROUP_PAGE_TIMED_OUT).into(),
                    ))
                });
            let _ = tx.send(loop_message(Msg::CatalogMore {
                epoch,
                device,
                display,
                group,
                result,
            }));
        });
    }
}

pub(super) fn more_result(
    state: &mut State,
    ctx: &Ctx,
    epoch: u64,
    device: String,
    display: String,
    group: v1::AgentCatalogGroup,
    result: Result<v1::AgentSessionPage, Error>,
) {
    if epoch != state.agents_epoch {
        return;
    }
    let pending = state
        .agent_catalog_pending
        .entry(display.clone())
        .or_default();
    *pending = pending.saturating_sub(1);
    match result {
        Ok(page) if !state.offline(&device) => {
            state.agent_catalog_pages.push((device, group, page))
        }
        Ok(_) => {}
        Err(error) => state.toast(t!(sessions::LOAD_MORE_FAILED, error = error), true),
    }
    if state.agent_catalog_pending.values().all(|n| *n == 0) {
        let stale = commit_catalog_pages(state);
        if stale {
            state.toast(t!(sessions::GROUPS_CHANGED), false);
        }
        super::agents::load_catalog(state, ctx);
    }
}

fn commit_catalog_pages(state: &mut State) -> bool {
    if state.agent_catalog_pending.values().any(|n| *n > 0) {
        return false;
    }
    let mut stale = false;
    for (device, base, page) in std::mem::take(&mut state.agent_catalog_pages) {
        if state.offline(&device) {
            continue;
        }
        if !state
            .agent_catalog_groups
            .iter()
            .any(|g| g.device_id == device && g == &base)
        {
            stale = true;
            continue;
        }
        // Section/Project metadata is not part of the visible partition. Keep
        // the latest watch metadata; a rename must not invalidate this page.
        for session in page
            .sessions
            .into_iter()
            .filter(|s| s.device_id == device && muster_agent::catalog::listed(s))
        {
            let key = crate::catalog::row_key(&session);
            if let Some(old) = state
                .agents
                .sessions
                .iter_mut()
                .find(|s| crate::catalog::row_key(s) == key)
            {
                *old = session;
            } else {
                state.agents.sessions.push(session);
            }
        }
        if let Some(mut group) = page.groups.into_iter().find(|g| g.key == base.key) {
            group.device_id = device.clone();
            if let Some(old) = state
                .agent_catalog_groups
                .iter_mut()
                .find(|g| g.device_id == device && g.key == base.key)
            {
                *old = group;
            }
        }
        // Native names already match this page. Keep the live metadata and
        // its device labels; a continuation must never revert another group.
    }
    stale
}

pub(super) fn restart_search(state: &mut State, ctx: &Ctx) {
    start_search(state, ctx, false);
}
fn start_search(state: &mut State, ctx: &Ctx, more: bool) {
    state.agents_search = None;
    state.agents_search_epoch += 1;
    if !more {
        state.agents_search_sessions.clear();
        state.agents.search_notices.clear();
        state.agents_search_cursors.clear();
        state.agents.search_has_more = false;
    }
    let query = state.agents.query.trim().to_string();
    state.agents.searching = !query.is_empty();
    if query.is_empty() {
        return;
    }
    let epoch = state.agents_search_epoch;
    let devices: Vec<_> = state
        .reachable_service_devices()
        .into_iter()
        .filter(|m| {
            state.agents.device_id.is_empty()
                || state.agents.device_id == "*"
                || state.agents.device_id == m.device_id
        })
        .filter(|m| !more || state.agents_search_cursors.contains_key(&m.device_id))
        .collect();
    state.agents_search_pending = devices.len();
    state.agents.searching = !devices.is_empty();
    let (watch, token) = state.new_watch();
    state.agents_search = Some(watch);
    for member in devices {
        let cursor = state
            .agents_search_cursors
            .get(&member.device_id)
            .cloned()
            .unwrap_or_default();
        let token = token.clone();
        let backend = ctx.backend.clone();
        let tx = ctx.tx.clone();
        let query = query.clone();
        let self_id = if member.is_self {
            member.device_id.clone()
        } else {
            state.self_id.clone()
        };
        tokio::spawn(async move {
            let run = async {
                tokio::time::sleep(Duration::from_millis(350)).await;
                let client = backend.client_for(&member.device_id, &self_id).await?;
                let response = client
                    .call(Req::AgentList(v1::AgentListRequest {
                        query: query.clone(),
                        search_cursor: cursor,
                        limit: 100,
                        ..Default::default()
                    }))
                    .await?;
                match response {
                    Resp::AgentSessions(mut page) if page.query == query => {
                        for s in &mut page.sessions {
                            s.device_id = member.device_id.clone();
                            s.device_name = member.name.clone();
                        }
                        Ok(page)
                    }
                    Resp::AgentSessions(_) => {
                        Err(Error::Unavailable(t!(sessions::SEARCH_NEEDS_UPDATE).into()))
                    }
                    _ => Err(Error::Unavailable(
                        t!(sessions::UNEXPECTED_SEARCH_RESPONSE).into(),
                    )),
                }
            };
            let result = tokio::select! {_=token.cancelled()=>None,r=tokio::time::timeout(Duration::from_secs(10),run)=>Some(r.unwrap_or_else(|_|Err(Error::Unavailable(t!(sessions::SEARCH_TIMED_OUT).into()))))};
            if let Some(result) = result {
                let _ = tx.send(loop_message(Msg::AgentSearch {
                    epoch,
                    device: member.device_id,
                    result,
                }));
            }
        });
    }
}
// An agentless member is an empty catalog. Match only the typed service-off
// response so transport failures and access denials remain visible.
pub(super) fn no_agent_service(error: &Error) -> bool {
    matches!(error, Error::Rpc(_) | Error::Unavailable(_))
        && muster_agent::display_text::names(
            error.message().named.as_deref(),
            muster_i18n::k::daemon_errors::AGENT_SERVICE_OFF_DEVICE,
        )
}

pub(super) fn failure_notice(state: &State, device: &str, error: &Error) -> String {
    let name = state
        .network
        .as_ref()
        .and_then(|network| {
            network
                .members
                .iter()
                .find(|member| member.device_id == device)
        })
        .map(|member| member.name.as_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(device);
    match error {
        Error::Unauthorized(message) => {
            // Some peers include the category in the wire message as well as the code.
            let reason = message.strip_prefix("unauthorized: ").unwrap_or(message);
            if reason.is_empty() {
                t!(sessions::ACCESS_DENIED, name = name)
            } else {
                t!(
                    sessions::ACCESS_DENIED_BECAUSE,
                    name = name,
                    reason = reason
                )
            }
        }
        _ => format!("{name}: {error}"),
    }
}

pub(super) fn result(
    state: &mut State,
    epoch: u64,
    device: String,
    result: Result<v1::AgentSessionPage, Error>,
) {
    if epoch != state.agents_search_epoch || state.agents.query.trim().is_empty() {
        return;
    }
    state.agents_search_pending = state.agents_search_pending.saturating_sub(1);
    state.agents.searching = state.agents_search_pending > 0;
    if state.offline(&device) {
        return;
    }
    match result {
        Ok(page) if page.query == state.agents.query.trim() => {
            state.agents_search_cursors.remove(&device);
            if !page.next_cursor.is_empty() {
                state
                    .agents_search_cursors
                    .insert(device.clone(), page.next_cursor);
            }
            state.agents.search_has_more = !state.agents_search_cursors.is_empty();
            let existing: std::collections::HashSet<_> = state
                .agents_search_sessions
                .iter()
                .map(|s| (s.device_id.clone(), s.id.clone()))
                .collect();
            state
                .agents_search_sessions
                .extend(page.sessions.into_iter().filter(|s| {
                    // Side chats are found through their parent (ADR 0007).
                    s.device_id == device
                        && muster_agent::catalog::listed(s)
                        && !existing.contains(&(s.device_id.clone(), s.id.clone()))
                }));
            if !page.notice.is_empty() && !state.agents.search_notices.contains(&page.notice) {
                state.agents.search_notices.push(page.notice);
            }
        }
        Ok(_) => {}
        Err(error) if no_agent_service(&error) => {}
        Err(error) => {
            let notice = failure_notice(state, &device, &error);
            state.agents.search_notices.push(notice);
        }
    }
}

pub(super) fn organize(state: &mut State, ctx: &Ctx, a: app::AgentOrganize) {
    use v1::agent_organize_request::Action;
    let Some(session) = state
        .agents
        .sessions
        .iter()
        .chain(state.agents_search_sessions.iter())
        .find(|s| crate::catalog::row_key(s) == a.row_key)
        .cloned()
    else {
        state.toast(t!(sessions::REFRESH_BEFORE_ORGANIZING), true);
        return;
    };
    if state.agent_organizing.contains(&a.row_key) {
        return;
    }
    let Ok(action) = Action::try_from(a.action) else {
        return;
    };
    let allowed = match action {
        Action::Pin | Action::Unpin => crate::catalog::can_organize(state, &session),
        Action::Archive => crate::catalog::can_archive(state, &session),
        // Ignore stale Section/Project UI intents while those controls are disabled.
        _ => false,
    };
    if !allowed {
        return;
    }
    let muster = action == Action::Archive && session.muster_archivable;
    state.agent_organizing.insert(a.row_key.clone());
    let tx = ctx.tx.clone();
    let epoch = state.chat_call_epoch;
    spawn(ctx, async move {
        let result = super::operations::protected_chat_call(
            tx,
            epoch,
            session.device_id,
            session.provider,
            Req::AgentOrganize(v1::AgentOrganizeRequest {
                session: session.id,
                action: a.action,
                section_id: a.section_id,
                name: a.name,
                ..Default::default()
            }),
        )
        .await;
        Msg::Organized {
            key: a.row_key,
            muster,
            result,
        }
    });
}
pub(super) fn organized(
    state: &mut State,
    ctx: &Ctx,
    key: String,
    muster: bool,
    result: Result<Resp, Error>,
) {
    state.agent_organizing.remove(&key);
    match result {
        Ok(Resp::OpResult(r))
            if matches!(
                v1::op_result::Status::try_from(r.status),
                Ok(v1::op_result::Status::Applied | v1::op_result::Status::Duplicate)
            ) =>
        {
            state.toast(
                if muster {
                    t!(sessions::ARCHIVED_IN_MUSTER)
                } else {
                    t!(sessions::NATIVE_APP_UPDATED)
                },
                false,
            )
        }
        Ok(Resp::OpResult(r)) => state.toast(
            if r.message.is_empty() {
                t!(sessions::NATIVE_RESULT_UNCONFIRMED)
            } else {
                r.message
            },
            true,
        ),
        Ok(_) => state.toast(t!(sessions::UNEXPECTED_ORGANIZE_RESPONSE), true),
        Err(e) => state.toast(e.shown(), true),
    }
    super::agents::load_catalog(state, ctx);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stale_searches_and_wrong_devices_cannot_replace_results() {
        let mut state = State::new(false, Some("host".into()));
        state.agents.query = "new".into();
        state.agents_search_epoch = 2;
        state.agents_search_pending = 1;
        state.agents.searching = true;
        let page = || v1::AgentSessionPage {
            query: "new".into(),
            sessions: vec![v1::AgentSession {
                id: "same".into(),
                device_id: "host".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        result(&mut state, 1, "host".into(), Ok(page()));
        assert!(state.agents_search_sessions.is_empty());
        assert!(state.agents.searching);
        result(&mut state, 2, "other".into(), Ok(page()));
        assert!(state.agents_search_sessions.is_empty());
        result(&mut state, 2, "host".into(), Ok(page()));
        assert_eq!(state.agents_search_sessions.len(), 1);
        state.agents.query.clear();
        result(&mut state, 2, "host".into(), Ok(page()));
        assert_eq!(state.agents_search_sessions.len(), 1);
    }
}

#[cfg(test)]
mod paging_regressions {
    use super::*;

    #[test]
    fn only_an_explicitly_absent_agent_service_is_quiet() {
        let off = muster_agent::display_text::keyed(
            muster_i18n::k::daemon_errors::AGENT_SERVICE_OFF_DEVICE,
            &[],
        );
        assert!(no_agent_service(&Error::Rpc(off.clone())));
        assert!(!no_agent_service(&Error::Unauthorized(off)));
        assert!(!no_agent_service(&Error::Unavailable("timeout".into())));
    }

    fn staged(state: &mut State, key: &str, id: &str) {
        let base = v1::AgentCatalogGroup {
            device_id: "host".into(),
            key: key.into(),
            next_cursor: "next".into(),
            ..Default::default()
        };
        state.agent_catalog_groups.push(base.clone());
        state.agent_catalog_pages.push((
            "host".into(),
            base,
            v1::AgentSessionPage {
                sessions: vec![v1::AgentSession {
                    id: id.into(),
                    device_id: "host".into(),
                    ..Default::default()
                }],
                groups: vec![v1::AgentCatalogGroup {
                    key: key.into(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        ));
    }
    #[test]
    fn pages_wait_for_all_sources_and_survive_an_old_watch_frame() {
        let mut state = State::new(false, Some("host".into()));
        staged(&mut state, "one", "first-page");
        state.agent_catalog_pending.insert("display".into(), 1);
        assert!(!commit_catalog_pages(&mut state));
        assert!(state.agents.sessions.is_empty());
        assert_eq!(state.agent_catalog_pages.len(), 1);
        // A watch frame with the original visible IDs can arrive here.
        state.agents.sessions = vec![v1::AgentSession {
            id: "initial".into(),
            device_id: "host".into(),
            ..Default::default()
        }];
        staged(&mut state, "two", "second-page");
        state.agent_catalog_pending.insert("display".into(), 0);
        assert!(!commit_catalog_pages(&mut state));
        assert_eq!(state.agents.sessions.len(), 3);
        assert!(state.agent_catalog_pages.is_empty());
    }
    #[test]
    fn hidden_section_rename_does_not_discard_the_next_session_page() {
        let mut state = State::new(false, Some("host".into()));
        staged(&mut state, "one", "stale");
        state.agents.native_sections.push(v1::AgentSection {
            device_id: "host".into(),
            id: "other".into(),
            title: "Renamed".into(),
            ..Default::default()
        });
        state.agent_catalog_pages[0]
            .2
            .sections
            .push(v1::AgentSection {
                id: "other".into(),
                title: "Old".into(),
                ..Default::default()
            });
        assert!(!commit_catalog_pages(&mut state));
        assert_eq!(state.agents.native_sections[0].title, "Renamed");
        assert_eq!(state.agents.sessions.len(), 1);
    }
    #[test]
    fn changed_native_group_rejects_stale_continuation() {
        let mut state = State::new(false, Some("host".into()));
        staged(&mut state, "one", "stale");
        state.agent_catalog_groups[0].next_cursor = "changed".into();
        assert!(commit_catalog_pages(&mut state));
        assert!(state.agents.sessions.is_empty());
    }
    /// An older host still pages and finds side chats; they stay under
    /// their parent (ADR 0007).
    #[test]
    fn side_chats_never_join_continuation_pages_or_search_results() {
        const PARENT: &str = "11111111-1111-4111-8111-111111111111";
        let row = |id: &str, relationship: &str| v1::AgentSession {
            id: id.into(),
            provider: "codex".into(),
            relationship: relationship.into(),
            parent_session_id: if relationship.is_empty() { "" } else { PARENT }.into(),
            device_id: "host".into(),
            ..Default::default()
        };
        let rows = || {
            vec![
                row(PARENT, ""),
                row(&format!("btw:{PARENT}:{:032x}", 1), "sidechat"),
                row("22222222-2222-4222-8222-222222222222", "sidechat"),
            ]
        };
        let mut state = State::new(false, Some("host".into()));
        staged(&mut state, "one", "first");
        state.agent_catalog_pages[0].2.sessions = rows();
        assert!(!commit_catalog_pages(&mut state));
        let ids: Vec<_> = state
            .agents
            .sessions
            .iter()
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(ids, [PARENT]);
        state.agents.query = "why".into();
        state.agents_search_epoch = 1;
        state.agents_search_pending = 1;
        result(
            &mut state,
            1,
            "host".into(),
            Ok(v1::AgentSessionPage {
                query: "why".into(),
                sessions: rows(),
                ..Default::default()
            }),
        );
        let ids: Vec<_> = state
            .agents_search_sessions
            .iter()
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(ids, [PARENT]);
    }
}
